//! Fabrication checks consume only the active perimeter, independently per board.
use crate::geometry2d::{add, centered_rect, paths, regular_polygon, rotate_point};
use crate::{geometry, model::*, outline_versions};
use boardstudio_contracts::{path_contains, path_signed_area};
use std::borrow::Cow;

type Path = Vec<[f64; 2]>;
type ErodedCores = Option<Vec<Vec<Path>>>;

#[cfg(test)]
mod erosion_tests;

// Keep the last eligible input for up to four active boards. When all slots
// are occupied, validate additional boards without displacing the warm ones.
// Bound the retained payload so oversized geometry gets a full erosion.
const EROSION_CACHE_BOARDS: usize = 4;
const EROSION_CACHE_BOARD_BYTES: usize = 128 * 1024;

#[derive(Default)]
pub(crate) struct ErosionCache {
    entries: Vec<ErosionEntry>,
    #[cfg(test)]
    pub(super) disabled: bool,
    #[cfg(test)]
    pub(super) hits: usize,
}

struct ErosionEntry {
    board_id: String,
    material: Vec<Contour>,
    width: u64,
    cores: Vec<ErodedCores>,
}

impl ErosionCache {
    pub(super) fn clear(&mut self) {
        self.entries = Vec::new();
    }

    fn remove(&mut self, board_id: &str) -> Option<ErosionEntry> {
        let index = self
            .entries
            .iter()
            .position(|entry| entry.board_id == board_id)?;
        Some(self.entries.remove(index))
    }

    fn cores(
        &mut self,
        board: &BoardContours,
        paths: &[Path],
        width: f64,
        clipper: &mut geometry::OutlineClipper,
    ) -> Cow<'_, [ErodedCores]> {
        let mut compute = || erode(&board.contours, paths, width, clipper);
        #[cfg(test)]
        if self.disabled {
            return Cow::Owned(compute());
        }
        let entry = if let Some(entry) = self.remove(&board.board_id).filter(|entry| {
            entry.width == width.to_bits() && same_material(&entry.material, &board.contours)
        }) {
            #[cfg(test)]
            {
                self.hits += 1;
            }
            entry
        } else {
            let cores = compute();
            if self.entries.len() == EROSION_CACHE_BOARDS
                || erosion_payload(&board.board_id, &board.contours, &cores)
                    > EROSION_CACHE_BOARD_BYTES
            {
                return Cow::Owned(cores);
            }
            ErosionEntry {
                board_id: board.board_id.clone(),
                material: board.contours.clone(),
                width: width.to_bits(),
                cores,
            }
        };
        let index = self.entries.len();
        self.entries.push(entry);
        Cow::Borrowed(&self.entries[index].cores)
    }
}

fn same_material(left: &[Contour], right: &[Contour]) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(a, b)| {
            a.hole == b.hole
                && a.points.len() == b.points.len()
                && a.points
                    .iter()
                    .zip(&b.points)
                    .all(|(a, b)| a.x.to_bits() == b.x.to_bits() && a.y.to_bits() == b.y.to_bits())
        })
}

fn erosion_payload(board_id: &str, material: &[Contour], cores: &Vec<ErodedCores>) -> usize {
    // The key is cloned into tightly sized vectors. Include the capacities of
    // the clipper output we carry over, including nested vectors and holes.
    board_id.len()
        + std::mem::size_of_val(material)
        + material
            .iter()
            .map(|ring| std::mem::size_of_val(ring.points.as_slice()))
            .sum::<usize>()
        + cores.capacity() * size_of::<ErodedCores>()
        + cores
            .iter()
            .flatten()
            .map(|shapes| {
                shapes.capacity() * size_of::<Vec<Path>>()
                    + shapes
                        .iter()
                        .map(|shape| {
                            shape.capacity() * size_of::<Path>()
                                + shape
                                    .iter()
                                    .map(|path| path.capacity() * size_of::<[f64; 2]>())
                                    .sum::<usize>()
                        })
                        .sum::<usize>()
            })
            .sum::<usize>()
}

fn erode(
    contours: &[Contour],
    paths: &[Path],
    width: f64,
    clipper: &mut geometry::OutlineClipper,
) -> Vec<ErodedCores> {
    let rings = || contours.iter().zip(paths);
    let holes: Vec<_> = rings()
        .filter(|(contour, _)| contour.hole)
        .map(|(_, path)| path.as_slice())
        .collect();
    rings()
        .filter(|(contour, _)| !contour.hole)
        .map(|(_, outer)| {
            let region = clipper.difference(outer, &holes);
            geometry::miter_offset_shapes(&region, -width / 2.0)
        })
        .collect()
}

// withClosureClearance projects case bosses as owned NPTH cutters. They remove
// material where a closure crosses the PCB, including intentional edge notches;
// their courtyard is a clearance region, not a component body requiring support.
fn closure_clearance(part: &Part, definition: &PartDefinition) -> bool {
    part.id.starts_with("case-closure/")
        && definition.id.starts_with("assembly-closure/definition/")
        && part
            .outline
            .as_ref()
            .is_some_and(|outline| outline.excluded)
        && definition
            .generator
            .as_ref()
            .is_some_and(|generator| generator.source == "ceoloide/mounting_hole_npth")
        && !definition.pads.is_empty()
        && definition.terminals.is_empty()
        && definition
            .pads
            .iter()
            .all(|pad| pad.plated == Some(false) && pad.number.is_empty() && pad.drill.is_some())
}

struct Material {
    paths: Vec<Path>,
    edge_bounds: Vec<[f64; 4]>,
}
impl Material {
    fn new(contours: &[Contour]) -> Self {
        let paths = paths(contours);
        let edge_bounds = paths
            .iter()
            .flat_map(|path| {
                path.iter()
                    .zip(path.iter().cycle().skip(1))
                    .take(path.len())
                    .map(|(a, b)| {
                        [
                            a[0].min(b[0]),
                            a[1].min(b[1]),
                            a[0].max(b[0]),
                            a[1].max(b[1]),
                        ]
                    })
            })
            .collect();
        Self { paths, edge_bounds }
    }
    fn contains(&self, p: [f64; 2]) -> bool {
        self.paths
            .iter()
            .fold(false, |inside, path| inside ^ path_contains(path, p))
    }
}
fn contour(path: Path) -> Contour {
    Contour {
        points: path
            .into_iter()
            .map(|p| Vec2 { x: p[0], y: p[1] })
            .collect(),
        hole: false,
    }
}
fn pad_path(at: Vec2, size: Vec2, shape: &PadShape, rotation: f64) -> Vec<Vec2> {
    let (hx, hy) = (size.x / 2.0, size.y / 2.0);
    let points = match shape {
        PadShape::Circle => regular_polygon(Vec2::default(), hx, hy, 64, true),
        PadShape::Oval => {
            let r = hx.min(hy);
            (0..64)
                .map(|i| {
                    let angle = i as f64 * std::f64::consts::TAU / 64.0;
                    let x = angle.cos();
                    let y = angle.sin();
                    Vec2 {
                        x: x * r + x.signum() * (hx - r),
                        y: y * r + y.signum() * (hy - r),
                    }
                })
                .collect()
        }
        // Persisted pad projections do not carry a roundrect ratio; use its conservative envelope.
        _ => centered_rect(size).to_vec(),
    };
    let (sin, cos) = rotation.to_radians().sin_cos();
    points
        .into_iter()
        .map(|p| add(at, rotate_point(p, sin, cos)))
        .collect()
}
fn world_transform(doc: &ProjectDoc, part: &Part) -> impl Fn(&[Vec2]) -> Path {
    // Ticket 12: half-frame parts validate at their evaluated board pose.
    let pose = crate::matrix::layout::evaluated_part_pose(doc, part);
    let (sin, cos) = pose.rotation.to_radians().sin_cos();
    let back = part.side == Side::Back;
    move |points| {
        points
            .iter()
            .map(|p| {
                let x = if back { -p.x } else { p.x };
                [
                    pose.at.x + x * cos - p.y * sin,
                    pose.at.y + x * sin + p.y * cos,
                ]
            })
            .collect()
    }
}

fn support_paths(
    definition: &PartDefinition,
    native: Option<&MechanicalGeometry>,
) -> Vec<Vec<Vec2>> {
    let mut paths = vec![];
    for pad in &definition.pads {
        let rotation = pad.rotation.unwrap_or_default();
        paths.push(pad_path(pad.at, pad.size, &pad.shape, rotation));
        if let Some(drill) = pad.drill {
            paths.push(pad_path(
                pad.at,
                Vec2 { x: drill, y: drill },
                &PadShape::Circle,
                rotation,
            ));
        }
    }
    for hole in definition
        .mechanical_profile
        .iter()
        .flat_map(|profile| profile.pcb_holes.iter().flatten())
    {
        paths.push(pad_path(
            hole.at,
            Vec2 {
                x: hole.diameter,
                y: hole.diameter,
            },
            &PadShape::Circle,
            0.0,
        ));
    }
    // Native source carries slot dimensions/offsets absent from the Pad projection.
    for primitive in native.into_iter().flat_map(|geometry| &geometry.primitives) {
        if let MechanicalShape::Drill {
            at,
            size,
            offset,
            rotation_degrees,
            shape,
            ..
        } = &primitive.geometry
        {
            let (sin, cos) = rotation_degrees.to_radians().sin_cos();
            let center = add(*at, rotate_point(*offset, sin, cos));
            let shape = if *shape == MechanicalDrillShape::Oval {
                PadShape::Oval
            } else {
                PadShape::Circle
            };
            paths.push(pad_path(center, *size, &shape, *rotation_degrees));
        }
    }
    paths
}
fn missing(
    path: &Path,
    material: &Material,
    clearance: f64,
    clipper: &mut geometry::OutlineClipper,
) -> bool {
    if path.len() < 3
        || path
            .iter()
            .flatten()
            .any(|coordinate| !coordinate.is_finite())
        || path_signed_area(path).abs() < 1e-9
    {
        return false;
    }
    let bounds = path.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |b, p| {
            [
                b[0].min(p[0]),
                b[1].min(p[1]),
                b[2].max(p[0]),
                b[3].max(p[1]),
            ]
        },
    );
    // If no perimeter/hole edge reaches this expanded bounding box, membership
    // is constant over the entire required region. Only boundary cases need clipping.
    let intersects = material.edge_bounds.iter().any(|edge| {
        edge[2] >= bounds[0] - clearance
            && edge[0] <= bounds[2] + clearance
            && edge[3] >= bounds[1] - clearance
            && edge[1] <= bounds[3] + clearance
    });
    if !intersects {
        return !material.contains(path[0]);
    }
    let difference = if clearance > 0.0 {
        let Some(required) = geometry::miter_offset_path(path, clearance) else {
            return true;
        };
        clipper.difference(&required, &material.paths)
    } else {
        clipper.difference(path, &material.paths)
    };
    difference
        .iter()
        .flatten()
        .map(|ring| path_signed_area(ring).abs())
        .sum::<f64>()
        > 0.000_001
}

pub(crate) fn validate(
    doc: &ProjectDoc,
    boards: &[BoardContours],
    sources: &[BoardOutlineScene],
    mut erosions: Option<&mut ErosionCache>,
) -> (Vec<Finding>, Vec<FindingMarker>) {
    let mut findings = vec![];
    let mut markers = vec![];
    let mut clipper = geometry::OutlineClipper::default();
    if let Some(cache) = erosions.as_deref_mut() {
        cache
            .entries
            .retain(|entry| boards.iter().any(|board| board.board_id == entry.board_id));
    }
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
        .collect::<std::collections::BTreeMap<_, _>>();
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
        .collect::<std::collections::BTreeMap<_, _>>();
    // Simplicity is a property of the definition's local courtyard. The fit
    // and marker geometry below still depend on each part's evaluated pose.
    let mut valid_courtyards = std::collections::BTreeMap::new();
    for board in &doc.boards {
        let Some(resolved) = boards.iter().find(|item| item.board_id == board.id) else {
            continue;
        };
        let source = sources.iter().find(|item| item.board_id == board.id);
        let features = outline_versions::features(doc, board);
        let settings = outline_versions::settings(doc, &board.id)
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
            .unwrap_or_default();
        let repair = settings.repair.unwrap_or_default();
        let mut report = |suffix: String,
                          message: String,
                          target: Option<&str>,
                          regions: Vec<Contour>,
                          severity: Severity| {
            let id = format!("board:{}:outline:{suffix}", board.id);
            findings.push(Finding {
                id: id.clone(),
                severity,
                scope: Scope::Pcb,
                message,
                target_ids: std::iter::once(board.id.clone())
                    .chain(target.map(str::to_owned))
                    .collect(),
            });
            if !regions.is_empty() {
                markers.push(FindingMarker {
                    finding_id: id,
                    board_id: board.id.clone(),
                    contours: regions,
                });
            }
        };
        let valid_settings = [
            repair.maximum_gap_span,
            repair.minimum_connection_width,
            repair.edge_clearance,
        ]
        .iter()
        .all(|value| value.is_finite() && *value >= 0.0);
        if (!valid_settings
            || repair.minimum_connection_width == 0.0
            || resolved.contours.is_empty())
            && let Some(cache) = erosions.as_deref_mut()
        {
            cache.remove(&board.id);
        }
        if !valid_settings {
            report("settings".into(), "Gap span, minimum connection width and edge clearance must be finite and nonnegative".into(), None, resolved.contours.clone(), Severity::Error);
            continue;
        }
        let generated = doc
            .board_outlines
            .iter()
            .find(|state| state.board_id == board.id)
            .is_none_or(|state| state.active_version_id.is_none());
        if generated
            && let Some((gap_id, message)) = outline_versions::protection_problem(doc, &board.id)
        {
            let regions = outline_versions::active_snapshot(doc, &board.id)
                .into_iter()
                .flat_map(|snapshot| &snapshot.protected_gaps)
                .filter(|gap| gap.id == gap_id)
                .map(|gap| Contour {
                    points: gap.points.iter().map(|p| p.at).collect(),
                    hole: false,
                })
                .collect();
            report(
                format!("keep-gap:{gap_id}"),
                format!(
                    "{message}. Last valid outline retained; remove Keep gap or restore its sources."
                ),
                None,
                regions,
                Severity::Error,
            );
        }
        let regions = resolved
            .contours
            .iter()
            .filter(|contour| !contour.hole)
            .count();
        let expected = outline_versions::expected_regions(doc, &board.id);
        if regions > expected {
            report(
                "disconnected".into(),
                "Outline contains an unintended disconnected region; reconnect or remove it".into(),
                None,
                resolved.contours.clone(),
                Severity::Error,
            );
        }
        let material = Material::new(&resolved.contours);
        if material.paths.is_empty() {
            continue;
        }
        for part in doc
            .parts
            .iter()
            .filter(|part| board.part_ids.contains(&part.id))
        {
            let Some(definition) = doc
                .definitions
                .iter()
                .find(|definition| definition.id == part.definition_id)
            else {
                continue;
            };
            if definition.kind == PartKind::Utility || closure_clearance(part, definition) {
                continue;
            }
            let required = &support[definition.id.as_str()];
            let world = world_transform(doc, part);
            let effective = definition.effective_courtyard(part.keycap);
            let body = world(&effective.points);
            if let Some(Some(Err(error))) = native.get(definition.id.as_str()) {
                report(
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
                .filter(|path| missing(path, &material, repair.edge_clearance, &mut clipper))
                .map(contour)
                .collect();
            if !outside.is_empty() {
                report(
                    format!("support:{}", part.id),
                    format!(
                        "{}: required pad or drill support lies outside the active outline or its {:.3} mm edge clearance",
                        part.reference, repair.edge_clearance
                    ),
                    Some(&part.id),
                    outside,
                    Severity::Error,
                );
            }
            if effective.source == CourtyardSource::Authored
                && !*valid_courtyards
                    .entry(definition.id.as_str())
                    .or_insert_with(|| geometry::valid_polygon(&definition.courtyard))
            {
                report(
                    format!("body-source:{}", part.id),
                    format!("{}: courtyard support geometry is invalid", part.reference),
                    Some(&part.id),
                    vec![contour(body.clone())],
                    Severity::Error,
                );
            }
            if effective.source == CourtyardSource::Authored
                && missing(&body, &material, 0.0, &mut clipper)
            {
                let permitted = part
                    .outline
                    .as_ref()
                    .is_some_and(|outline| outline.allow_body_overhang);
                // Without pad/drill sources, the courtyard is the conservative required-support fallback.
                let blocker = !permitted;
                report(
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
                if missing(&keycap, &material, 0.0, &mut clipper) {
                    report(
                        format!("keycap:{}", part.id),
                        format!("{}: keycap overhangs the outline", part.reference),
                        Some(&part.id),
                        vec![contour(keycap)],
                        Severity::Warning,
                    );
                }
            }
        }
        if repair.minimum_connection_width > 0.0 {
            if let Some(source) = source {
                for bridge in &source.bridges {
                    if bridge.width + 0.001 < repair.minimum_connection_width {
                        report(
                            format!("bridge:{}", bridge.id),
                            format!(
                                "Connection width {:.3} mm is below the {:.3} mm minimum",
                                bridge.width, repair.minimum_connection_width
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
            // Erosion detects physical bottlenecks, including manually edited necks.
            let width = repair.minimum_connection_width;
            let cores = match erosions.as_deref_mut() {
                Some(cache) => cache.cores(resolved, &material.paths, width, &mut clipper),
                None => Cow::Owned(erode(
                    &resolved.contours,
                    &material.paths,
                    width,
                    &mut clipper,
                )),
            };
            for (index, cores) in cores.iter().enumerate() {
                if let Some(cores) = cores {
                    let substantial: Vec<_> = cores
                        .iter()
                        .filter(|shape| {
                            path_signed_area(&shape[0]).abs()
                                > repair.minimum_connection_width.powi(2)
                        })
                        .collect();
                    if substantial.len() > 1 {
                        let mut regions = vec![];
                        for pair in substantial.windows(2) {
                            let Some((a, b)) = pair[0][0]
                                .iter()
                                .flat_map(|a| pair[1][0].iter().map(move |b| (*a, *b)))
                                .min_by(|(a, b), (c, d)| {
                                    (a[0] - b[0])
                                        .hypot(a[1] - b[1])
                                        .total_cmp(&(c[0] - d[0]).hypot(c[1] - d[1]))
                                })
                            else {
                                continue;
                            };
                            let length = (b[0] - a[0]).hypot(b[1] - a[1]).max(0.001);
                            let normal = [
                                -(b[1] - a[1]) / length * repair.minimum_connection_width,
                                (b[0] - a[0]) / length * repair.minimum_connection_width,
                            ];
                            regions.push(contour(vec![
                                [a[0] - normal[0], a[1] - normal[1]],
                                [b[0] - normal[0], b[1] - normal[1]],
                                [b[0] + normal[0], b[1] + normal[1]],
                                [a[0] + normal[0], a[1] + normal[1]],
                            ]));
                        }
                        report(
                            format!("connection:{index}"),
                            format!(
                                "A connection is narrower than the configured {:.3} mm minimum",
                                repair.minimum_connection_width
                            ),
                            None,
                            regions,
                            Severity::Error,
                        );
                    }
                }
            }
        }
    }
    (findings, markers)
}

pub(crate) fn feature_markers(
    doc: &ProjectDoc,
    findings: &[Finding],
    existing: &[FindingMarker],
) -> Vec<FindingMarker> {
    // Scene assembly already prefers specific markers for the same finding and
    // board. Avoid constructing fallback geometry that would be discarded.
    let covered: std::collections::BTreeSet<_> = existing
        .iter()
        .map(|marker| (marker.board_id.as_str(), marker.finding_id.as_str()))
        .collect();
    let mut markers = vec![];
    for board in &doc.boards {
        for feature in outline_versions::features(doc, board) {
            let feature_id = feature.id();
            let mut matching = findings
                .iter()
                .filter(|finding| {
                    finding.severity == Severity::Error
                        && !covered.contains(&(board.id.as_str(), finding.id.as_str()))
                        && finding.target_ids.iter().any(|id| id == feature_id)
                })
                .peekable();
            if matching.peek().is_none() {
                continue;
            }
            let points = match &feature {
                OutlineFeature::Polygon {
                    points,
                    anchor_part_id,
                    ..
                } => {
                    if let Some(part) = anchor_part_id
                        .as_ref()
                        .and_then(|id| doc.parts.iter().find(|part| &part.id == id))
                    {
                        contour(world_transform(doc, part)(points)).points
                    } else {
                        points.clone()
                    }
                }
                OutlineFeature::Rect {
                    center,
                    size,
                    rotation,
                    anchor_part_id,
                    ..
                } => {
                    let points = pad_path(
                        *center,
                        *size,
                        &PadShape::Rect,
                        rotation.unwrap_or_default(),
                    );
                    if let Some(part) = anchor_part_id
                        .as_ref()
                        .and_then(|id| doc.parts.iter().find(|part| &part.id == id))
                    {
                        contour(world_transform(doc, part)(&points)).points
                    } else {
                        points
                    }
                }
                _ => vec![],
            };
            if points.is_empty() {
                continue;
            }
            for finding in matching {
                markers.push(FindingMarker {
                    finding_id: finding.id.clone(),
                    board_id: board.id.clone(),
                    contours: vec![Contour {
                        points: points.clone(),
                        hole: false,
                    }],
                });
            }
        }
    }
    for board in &doc.boards {
        for finding in findings.iter().filter(|finding| {
            !finding.id.starts_with("keycaps/")
                && !finding.id.ends_with("outline:corners:fitted")
                && !covered.contains(&(board.id.as_str(), finding.id.as_str()))
        }) {
            let contours: Vec<_> = doc
                .parts
                .iter()
                .filter(|part| {
                    finding.target_ids.contains(&part.id) && board.part_ids.contains(&part.id)
                })
                .filter_map(|part| {
                    doc.definitions
                        .iter()
                        .find(|definition| definition.id == part.definition_id)
                        .map(|definition| definition.effective_courtyard(part.keycap))
                        .filter(|effective| !effective.points.is_empty())
                        .map(|effective| contour(world_transform(doc, part)(&effective.points)))
                })
                .collect();
            if !contours.is_empty() {
                markers.push(FindingMarker {
                    finding_id: finding.id.clone(),
                    board_id: board.id.clone(),
                    contours,
                });
            }
        }
    }
    markers
}
