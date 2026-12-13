use super::*;
use crate::case::readers::{BodyDetails, OpFeatureKind};
use crate::geometry2d::{intersect_contours, regular_polygon, subtract_polygon as subtract};

struct Solid {
    contours: Vec<Contour>,
    z: f64,
    height: f64,
}

fn circle_contour(at: Vec2, diameter: f64) -> Vec<Contour> {
    vec![Contour {
        points: circle(at, diameter, false),
        hole: false,
    }]
}

struct Findings<'a> {
    board_id: &'a str,
    findings: Vec<Finding>,
    markers: Vec<FindingMarker>,
}

impl<'a> Findings<'a> {
    fn new(board_id: &'a str) -> Self {
        Self {
            board_id,
            findings: Vec::new(),
            markers: Vec::new(),
        }
    }

    fn push(
        &mut self,
        id: String,
        severity: Severity,
        scope: Scope,
        message: impl Into<String>,
        target_ids: Vec<String>,
        contours: Option<Vec<Contour>>,
    ) {
        self.findings.push(Finding {
            id: id.clone(),
            severity,
            scope,
            message: message.into(),
            target_ids,
        });
        if let Some(contours) = contours {
            self.markers.push(FindingMarker {
                finding_id: id,
                board_id: self.board_id.into(),
                contours,
            });
        }
    }

    fn finish(self) -> (Vec<Finding>, Vec<FindingMarker>) {
        (self.findings, self.markers)
    }
}

// Inspect the same prepared plate and shell contours consumed by exact CAD.
// Slice at every aperture elevation so a shallow cut never clears deeper material.
pub fn case_findings(
    doc: &ProjectDoc,
    board_id: &str,
    modules: &[ResolvedModule],
    prepared: &PreparedCaseAssemblyIR,
) -> (Vec<Finding>, Vec<FindingMarker>) {
    let mut out = Findings::new(board_id);
    if modules.is_empty() {
        return out.finish();
    }
    let bodies = prepared
        .bodies
        .iter()
        .filter(|body| body.body.pose.is_identity())
        .map(|body| (&body.body, BodyDetails::new(body)))
        .collect::<Vec<_>>();
    let travel = doc
        .mechanical
        .as_ref()
        .filter(|config| config.board_id == board_id)
        .and_then(|config| config.architecture.gasket_compression())
        .map_or(0.0, |compression| compression.downward_travel_mm);
    for module in modules {
        let Some(instance) =
            active_instances(doc, board_id).find(|instance| instance.id == module.id)
        else {
            continue;
        };
        let relative_travel = if instance.attachment == ModuleAttachment::Board {
            travel
        } else {
            0.0
        };
        let solids = module
            .board
            .iter()
            .map(|volume| occupied(volume, &module.board_holes, instance.service_clearance))
            .chain(
                module
                    .volumes
                    .iter()
                    .map(|volume| occupied(&volume.geometry, &[], instance.service_clearance)),
            )
            .collect::<Result<Vec<_>, _>>();
        let Ok(solids) = solids else { continue }; // Resolution already reports invalid service envelopes.
        for (body, details) in &bodies {
            let collisions = case_overlaps(details, &solids, relative_travel);
            if !collisions.is_empty() {
                out.push(
                    format!("module/{}/case-material/{}", module.id, body.id),
                    Severity::Error,
                    Scope::Case,
                    format!(
                        "Module clearance intersects solid {} material. Move the module or provide a reviewed aperture.",
                        body.name
                    ),
                    vec![module.id.clone(), body.id.clone()],
                    Some(collisions),
                );
            }
        }
    }
    out.finish()
}

fn case_overlaps(
    details: &BodyDetails<'_>,
    solids: &[Solid],
    relative_travel: f64,
) -> Vec<Contour> {
    if details.regions.is_empty() {
        return Vec::new();
    }
    let base = details.stock.low;
    let top = details.stock.high;
    let openings = || {
        details
            .openings
            .iter()
            .map(|detail| detail.opening.as_ref())
    };
    let mut elevations = vec![base, top];
    for opening in openings() {
        elevations.extend([
            opening.z.clamp(base, top),
            (opening.z + opening.height).clamp(base, top),
        ]);
    }
    let mut collisions = Vec::new();
    for region in &details.regions {
        let mut region_elevations = elevations.clone();
        let bores = || {
            region
                .mounts
                .iter()
                .filter_map(|mount| mount.bore.map(|bore| (mount.at, bore)))
        };
        for span in region
            .cavities
            .iter()
            .map(|cavity| cavity.span)
            .chain(bores().map(|(_, bore)| bore.span))
        {
            region_elevations.extend([span.low.clamp(base, top), span.high.clamp(base, top)]);
        }
        let split = |elevations: &mut Vec<f64>| {
            elevations.sort_unstable_by(f64::total_cmp);
            elevations.dedup();
        };
        split(&mut region_elevations);
        let drill = |material: &mut Vec<Contour>, midpoint| {
            for (at, bore) in bores().filter(|(_, bore)| bore.span.contains(midpoint)) {
                *material = subtract(material, &circle(at, bore.diameter, false));
            }
        };
        let mut intersect_slices =
            |elevations: &[f64], footprint: &[Contour], shell: bool, drilled: bool| {
                for interval in elevations
                    .windows(2)
                    .filter(|interval| interval[1] - interval[0] > 1e-9)
                {
                    let midpoint = (interval[0] + interval[1]) / 2.0;
                    let mut material = footprint.to_vec();
                    if shell {
                        for cavity in region
                            .cavities
                            .iter()
                            .filter(|cavity| cavity.span.contains(midpoint))
                        {
                            material = subtract(&material, &cavity.points);
                        }
                    }
                    if drilled {
                        drill(&mut material, midpoint);
                    }
                    for opening in openings().filter(|opening| {
                        midpoint > opening.z && midpoint < opening.z + opening.height
                    }) {
                        material = subtract(&material, &opening.points);
                    }
                    let solid = Solid {
                        contours: material,
                        z: interval[0],
                        height: interval[1] - interval[0],
                    };
                    collisions.extend(
                        solids
                            .iter()
                            .flat_map(|module| overlap(module, &solid, relative_travel)),
                    );
                }
            };
        let shell = std::iter::once(Contour {
            points: region.outer.to_vec(),
            hole: false,
        })
        .chain(region.holes.iter().map(|points| Contour {
            points: points.clone(),
            hole: true,
        }))
        .collect::<Vec<_>>();
        intersect_slices(&region_elevations, &shell, true, true);

        let bosses = region.mounts.iter().filter_map(|mount| {
            let boss = mount.boss?;
            Some((
                circle(mount.at, boss.diameter, true),
                boss.span.low,
                boss.span.high,
                true,
            ))
        });
        let supports = details.features.iter().filter_map(|detail| {
            let OpFeatureKind::SupportPrism {
                points, z, height, ..
            } = &detail.kind
            else {
                return None;
            };
            let points = points.clone();
            let z = *z;
            let height = *height;
            let clipped = intersect_contours(
                &[Contour {
                    points: points.clone(),
                    hole: false,
                }],
                &shell[..1],
            );
            (!clipped.is_empty()).then(|| (points.clone(), z, z + height, false))
        });
        for (points, low, high, drilled) in bosses.chain(supports) {
            let mut elevations = vec![low, high, base.clamp(low, high), top.clamp(low, high)];
            for opening in openings() {
                elevations.extend([
                    opening.z.clamp(low, high),
                    (opening.z + opening.height).clamp(low, high),
                ]);
            }
            if drilled {
                for (_, bore) in bores() {
                    elevations.extend([
                        bore.span.low.clamp(low, high),
                        bore.span.high.clamp(low, high),
                    ]);
                }
            }
            split(&mut elevations);
            // Legacy CAD drills bosses before adding supports, which may refill a bore.
            intersect_slices(
                &elevations,
                &[Contour {
                    points,
                    hole: false,
                }],
                false,
                drilled,
            );
        }
    }
    collisions
}

/// Adds designer-selected module supports to the matching generated case body.
/// The configured support must bridge the body mount plane to the resolved module
/// PCB face; no source dimensions are inferred here.
pub fn attach_case_supports(
    doc: &ProjectDoc,
    board_id: &str,
    modules: &[ResolvedModule],
    bodies: &mut [CaseIR],
) -> (Vec<Finding>, Vec<FindingMarker>) {
    let mut out = Findings::new(board_id);
    for module in modules {
        let Some(instance) = active_instances(doc, board_id).find(|m| m.id == module.id) else {
            continue;
        };
        if instance.attachment != ModuleAttachment::Case || module.mounts.is_empty() {
            continue;
        }
        let missing = super::missing_mount_supports(module);
        if !missing.is_empty() {
            for mount in missing {
                out.push(
                    format!("module/{}/mount-support/{}", module.id, mount.source_id),
                    Severity::Error,
                    Scope::Case,
                    format!(
                        "Module mount {} needs a designer-defined case support before exact case output.",
                        mount.source_id
                    ),
                    vec![module.id.clone(), board_id.into()],
                    Some(circle_contour(mount.at, mount.diameter)),
                );
            }
            continue;
        }
        for support in &module.mount_supports {
            let fits = |body: &CaseIR| {
                if body.body.board_id != board_id {
                    return false;
                }
                let base = body.body.z.unwrap_or(0.0);
                let boss_z = if body.body.is_lid_shell() {
                    base + body.body.wall_height_from_ops() - support.height
                } else {
                    base + body.body.thickness
                };
                (boss_z - support.z).abs() <= 1e-5
                    && body.body.thickness.is_finite()
                    && body.body.thickness > 0.0
                    && support_contacts_body(body, support)
            };
            let candidates = bodies
                .iter()
                .enumerate()
                .filter(|(_, body)| fits(body))
                .map(|(i, _)| i)
                .collect::<Vec<_>>();
            if candidates.len() != 1 {
                let contours = module
                    .mounts
                    .iter()
                    .find(|mount| mount.source_id == support.mount_id)
                    .map(|mount| circle_contour(mount.at, mount.diameter));
                out.push(
                    format!("module/{}/mount-support/{}", module.id, support.mount_id),
                    Severity::Error,
                    Scope::Case,
                    "The selected module support does not terminate on exactly one generated case-body boss plane with uninterrupted anchor material.",
                    vec![module.id.clone(), board_id.into()],
                    contours,
                );
                continue;
            }
            let entry = &mut bodies[candidates[0]];
            let base = entry.body.z.unwrap_or(0.0);
            let stock = match entry.body.extrude_z_span() {
                Some((lo, hi)) => (base.min(lo), (base + entry.body.thickness).max(hi)),
                None => (base, base + entry.body.thickness),
            };
            let body = &mut entry.body;
            // The annular support is a real boss: union the annulus and drill
            // the bore through the body's stock, extended over the boss span.
            let boss_lo = support.z;
            let boss_hi = support.z + support.height;
            let boss_id = unique_op_id(
                &body.ops,
                &format!("boss:module:{}:{}", module.id, support.mount_id),
            );
            body.ops.push(BodyOp::UnionCylinder {
                id: boss_id,
                at: support.at,
                radius: support.outer_diameter / 2.0,
                z_min: boss_lo,
                z_max: boss_hi,
                semantic: None,
            });
            let hole_id = unique_op_id(
                &body.ops,
                &format!("hole:module:{}:{}", module.id, support.mount_id),
            );
            body.ops.push(BodyOp::SubtractCylinder {
                id: hole_id,
                at: support.at,
                radius: support.hole_diameter / 2.0,
                z_min: stock.0.min(boss_lo),
                z_max: stock.1.max(boss_hi),
                semantic: None,
            });
        }
    }
    out.finish()
}

/// Adds designer-selected board-to-board standoffs and host PCB drill contours.
/// The host annulus must remain in host material; partial daughter-board support
/// is allowed with an explicit warning because the source mount can sit near an edge.
pub fn attach_board_supports(
    doc: &ProjectDoc,
    board_id: &str,
    modules: &[ResolvedModule],
    pcb_reference: Option<&mut CaseIR>,
    bodies: &mut Vec<CaseIR>,
) -> (Vec<Finding>, Vec<FindingMarker>) {
    let mut out = Findings::new(board_id);
    let Some(pcb_reference) = pcb_reference else {
        return out.finish();
    };
    for module in modules {
        let Some(instance) = active_instances(doc, board_id).find(|m| m.id == module.id) else {
            continue;
        };
        if instance.attachment != ModuleAttachment::Board || module.mounts.is_empty() {
            continue;
        }
        let missing = super::missing_mount_supports(module);
        for mount in &missing {
            out.push(
                format!("module/{}/board-support/{}", module.id, mount.source_id),
                Severity::Error,
                Scope::Pcb,
                format!(
                    "Module mount {} needs designer-defined PCB standoff and host drill dimensions before fabrication.",
                    mount.source_id
                ),
                vec![module.id.clone(), board_id.into()],
                Some(circle_contour(mount.at, mount.diameter)),
            );
        }
        if !missing.is_empty() {
            continue;
        }
        let Some(host) = doc.boards.iter().find(|board| board.id == board_id) else {
            continue;
        };
        let Some(module_board) = module_board_material(doc.revision, board_id, module) else {
            continue;
        };
        for support in &module.mount_supports {
            let module_contact_z = if instance.host_face == Side::Front {
                module
                    .board
                    .iter()
                    .map(|board| board.z)
                    .fold(f64::INFINITY, f64::min)
            } else {
                module
                    .board
                    .iter()
                    .map(|board| board.z + board.height)
                    .fold(f64::NEG_INFINITY, f64::max)
            };
            let host_contact_z = if instance.host_face == Side::Front {
                0.0
            } else {
                -host.thickness
            };
            let low = module_contact_z.min(host_contact_z);
            let high = module_contact_z.max(host_contact_z);
            let id = format!("module/{}/board-support/{}", module.id, support.mount_id);
            if (support.z - low).abs() > 1e-6
                || (support.z + support.height - high).abs() > 1e-6
                || !support_contacts_body(pcb_reference, support)
            {
                out.push(
                    id,
                    Severity::Error,
                    Scope::Case,
                    "The selected PCB standoff must contact both PCB faces, and its full annulus and host drill must fit within host PCB material.",
                    vec![module.id.clone(), board_id.into()],
                    Some(circle_contour(support.at, support.outer_diameter)),
                );
                continue;
            }
            let daughter_contact = support_contact_area(&module_board, support);
            let annulus_area = std::f64::consts::PI
                * (support.outer_diameter.powi(2) - support.hole_diameter.powi(2))
                / 4.0;
            if daughter_contact <= annulus_area * 0.01 {
                out.push(
                    id,
                    Severity::Error,
                    Scope::Case,
                    "The selected PCB standoff has no meaningful contact with module PCB material.",
                    vec![module.id.clone(), board_id.into()],
                    Some(circle_contour(support.at, support.outer_diameter)),
                );
                continue;
            }
            if daughter_contact < annulus_area * 0.999 {
                out.push(
                    id,
                    Severity::Warning,
                    Scope::Pcb,
                    format!(
                        "The selected PCB standoff overhangs the module PCB; {:.0}% of its annulus contacts source-board material. Verify the fastening method and support during human review.",
                        100.0 * daughter_contact / annulus_area
                    ),
                    vec![module.id.clone(), board_id.into()],
                    Some(circle_contour(support.at, support.outer_diameter)),
                );
            }
            pcb_reference.contours.push(Contour {
                points: circle(support.at, support.hole_diameter, false),
                hole: true,
            });
            rebuild_pcb_reference_ops(pcb_reference);
            let mut standoff = crate::case::plate_case_ir(
                doc.revision,
                format!("module-standoff/{}/{}", module.id, support.mount_id),
                format!("{} · PCB standoff", module.id),
                board_id,
                Some(support.z),
                support.height,
                vec![
                    Contour {
                        points: circle(support.at, support.outer_diameter, true),
                        hole: false,
                    },
                    Contour {
                        points: circle(support.at, support.hole_diameter, false),
                        hole: true,
                    },
                ],
            );
            standoff.body.role = BodyRole::Spacer;
            // Standoffs are preparable BodyOp solids: carry the annulus as an
            // Extrude so kernel preparation accepts them.
            let z = standoff.body.z.unwrap_or(0.0);
            if let Ok(ops) = crate::case::grouped_extrude_ops(
                &standoff.contours,
                &standoff.body.id,
                "standoff",
                z,
                z + standoff.body.thickness,
            ) {
                standoff.body.ops = ops;
                if standoff.body.ops.len() > 1 {
                    standoff.body.allow_multi_shell = true;
                }
            }
            bodies.push(standoff);
        }
    }
    out.finish()
}

fn module_board_material(revision: u64, board_id: &str, module: &ResolvedModule) -> Option<CaseIR> {
    let first = module.board.first()?;
    let mut contours = module
        .board
        .iter()
        .map(|board| Contour {
            points: board.points.clone(),
            hole: false,
        })
        .collect::<Vec<_>>();
    contours.extend(module.board_holes.clone());
    Some(crate::case::plate_case_ir(
        revision,
        format!("module-board/{}", module.id),
        "Module PCB material",
        board_id,
        Some(first.z),
        first.height,
        contours,
    ))
}

fn support_contacts_body(body: &CaseIR, support: &ModuleSupportGeometry) -> bool {
    let annulus_area = std::f64::consts::PI
        * (support.outer_diameter.powi(2) - support.hole_diameter.powi(2))
        / 4.0;
    support_contact_area(body, support) >= annulus_area * (1.0 - 1e-6)
}

fn support_contact_area(body: &CaseIR, support: &ModuleSupportGeometry) -> f64 {
    // BodyOp bodies prepare with empty planar regions; their slab footprint
    // is inferred via BodyDetails. Raw contour bodies (module PCB material)
    // fall back to direct grouping.
    if let Ok(prepared) = crate::case::prepare(&CaseAssemblyIR {
        revision: body.revision,
        bodies: vec![body.clone()],
    }) && let Some(prepared) = prepared.bodies.first()
    {
        let details = BodyDetails::new(prepared);
        if !details.regions.is_empty() {
            return contact_area_from_regions(
                details.regions.iter().map(|region| {
                    (
                        region.outer.as_ref(),
                        region.holes.iter().map(|hole| hole.as_ref()).collect(),
                    )
                }),
                support,
            );
        }
    }
    let Ok(groups) = crate::case::group_outer_and_holes(&body.contours, &body.body.id) else {
        return 0.0;
    };
    contact_area_from_regions(
        groups
            .iter()
            .map(|(outer, holes)| (outer.as_slice(), holes.iter().map(Vec::as_slice).collect())),
        support,
    )
}

/// Rebuild the host PCB reference Extrude ops after a new drill contour is
/// pushed so contact checks see the current material.
fn rebuild_pcb_reference_ops(pcb_reference: &mut CaseIR) {
    let z = pcb_reference.body.z.unwrap_or(0.0);
    let thickness = pcb_reference.body.thickness;
    if let Ok(ops) = crate::case::grouped_extrude_ops(
        &pcb_reference.contours,
        &pcb_reference.body.id,
        "plate",
        z,
        z + thickness,
    ) {
        pcb_reference.body.ops = ops;
    }
    if pcb_reference.body.ops.len() > 1 {
        pcb_reference.body.allow_multi_shell = true;
    }
}

fn contact_area_from_regions<'a>(
    regions: impl Iterator<Item = (&'a [Vec2], Vec<&'a [Vec2]>)>,
    support: &ModuleSupportGeometry,
) -> f64 {
    let annulus = vec![
        Contour {
            points: circle(support.at, support.outer_diameter, true),
            hole: false,
        },
        Contour {
            points: circle(support.at, support.hole_diameter, false),
            hole: true,
        },
    ];
    let mut contact_area = 0.0;
    for (outer, holes) in regions {
        let mut material = vec![Contour {
            points: outer.to_vec(),
            hole: false,
        }];
        material.extend(holes.into_iter().map(|hole| Contour {
            points: hole.to_vec(),
            hole: true,
        }));
        let contact = intersect_contours(&annulus, &material);
        contact_area += contact
            .iter()
            .map(|contour| {
                let area = boardstudio_contracts::polygon_signed_area(&contour.points).abs();
                if contour.hole { -area } else { area }
            })
            .sum::<f64>();
    }
    contact_area.max(0.0)
}

// Circumscribe positive round material and inscribe its drill cuts: the polygon
// approximation cannot silently erase a possible collision with exact CAD.
fn circle(at: Vec2, diameter: f64, positive: bool) -> Vec<Vec2> {
    let radius = diameter
        / 2.0
        / if positive {
            (std::f64::consts::PI / 128.0).cos()
        } else {
            1.0
        };
    regular_polygon(at, radius, radius, 128, true)
}

fn unique_op_id(ops: &[BodyOp], base: &str) -> String {
    if !ops.iter().any(|op| op.id() == base) {
        return base.to_string();
    }
    let mut counter = 2;
    loop {
        let candidate = format!("{base}:{counter}");
        if !ops.iter().any(|op| op.id() == candidate) {
            return candidate;
        }
        counter += 1;
    }
}

fn occupied(volume: &CaseOpening, holes: &[Contour], clearance: f64) -> Result<Solid, String> {
    let mut contours = vec![Contour {
        points: volume.points.clone(),
        hole: false,
    }];
    if clearance > 0.0 {
        // A positive offset shrinks holes. If a hole's bounding box is no wider
        // than twice the offset on either axis, its inradius is at most the
        // clearance and the prepared contour cannot retain it. Skip those
        // contours before the expensive offset operation (splitter PCBs have
        // dozens of sub-millimetre drills that all collapse at 1 mm clearance).
        contours.extend(
            holes
                .iter()
                .filter(|hole| !hole_collapses_under_clearance(hole, clearance))
                .cloned(),
        );
        contours = crate::case::offset_contours(&contours, clearance, "module-service-envelope")?;
    } else {
        contours.extend_from_slice(holes);
    }
    Ok(Solid {
        contours,
        z: volume.z - clearance,
        height: volume.height + 2.0 * clearance,
    })
}

fn hole_collapses_under_clearance(hole: &Contour, clearance: f64) -> bool {
    let Some(first) = hole.points.first() else {
        return false;
    };
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (first.x, first.x, first.y, first.y);
    for point in &hole.points[1..] {
        min_x = min_x.min(point.x);
        max_x = max_x.max(point.x);
        min_y = min_y.min(point.y);
        max_y = max_y.max(point.y);
    }
    (max_x - min_x) / 2.0 <= clearance || (max_y - min_y) / 2.0 <= clearance
}

fn overlap(a: &Solid, b: &Solid, relative_travel: f64) -> Vec<Contour> {
    if a.z - relative_travel < b.z + b.height - 1e-9
        && a.z + a.height + relative_travel > b.z + 1e-9
    {
        intersect_contours(&a.contours, &b.contours)
    } else {
        vec![]
    }
}

fn report(
    result: &mut ModuleResolution,
    board_id: &str,
    id: String,
    targets: Vec<String>,
    message: &str,
    contours: Vec<Contour>,
) {
    if contours.is_empty() {
        return;
    }
    result.findings.push(Finding {
        id: id.clone(),
        scope: Scope::Case,
        severity: Severity::Error,
        message: message.into(),
        target_ids: targets,
    });
    result.markers.push(FindingMarker {
        finding_id: id,
        board_id: board_id.into(),
        contours,
    });
}

pub(super) fn collisions(doc: &ProjectDoc, board_id: &str, result: &mut ModuleResolution) {
    if result.modules.is_empty() {
        return;
    }
    let Some(host) = doc.boards.iter().find(|board| board.id == board_id) else {
        return;
    };
    let poses = crate::matrix::layout::EvaluatedPartIndex::build(doc);
    let mut components = Vec::new();
    for part in doc
        .parts
        .iter()
        .filter(|part| host.part_ids.contains(&part.id))
    {
        let definition = doc
            .definitions
            .iter()
            .find(|definition| definition.id == part.definition_id);
        let profile = definition
            .and_then(|definition| definition.mechanical_profile.as_ref())
            .or_else(|| {
                doc.mechanical
                    .as_ref()
                    .filter(|config| config.board_id == board_id)
                    .and_then(|config| {
                        config
                            .profiles
                            .iter()
                            .find(|profile| profile.definition_id == part.definition_id)
                    })
            });
        for volume in profile
            .into_iter()
            .flat_map(|profile| profile.clearance_volumes.iter().flatten())
        {
            // Ticket 12: collision solids follow the evaluated board pose of
            // half-frame parts.
            let pose = poses.evaluated_part_pose(part);
            let surface_frame = definition.is_some_and(|definition| {
                definition
                    .hardware_profile
                    .as_ref()
                    .is_some_and(|profile| profile.footprint_surface_volumes)
            });
            components.push((
                part.id.clone(),
                Solid {
                    contours: vec![Contour {
                        hole: false,
                        points: volume
                            .points
                            .iter()
                            .map(|point| {
                                crate::geometry::part_to_world(*point, &pose, part.side.clone())
                            })
                            .collect(),
                    }],
                    z: if surface_frame && part.side == Side::Back {
                        -host.thickness - volume.z - volume.height
                    } else {
                        volume.z
                    },
                    height: volume.height,
                },
            ));
        }
    }
    let (cache, _, _) = crate::geometry::outlines(doc, None, &[]);
    let (boards, _, _) = crate::geometry::board_contours(doc, &cache);
    let pcb = Solid {
        contours: boards
            .into_iter()
            .find(|board| board.board_id == board_id)
            .map_or_else(Vec::new, |board| board.contours),
        z: -host.thickness,
        height: host.thickness,
    };
    let travel = doc
        .mechanical
        .as_ref()
        .filter(|config| config.board_id == board_id)
        .and_then(|config| config.architecture.gasket_compression())
        .map_or(0.0, |compression| compression.downward_travel_mm);
    let mut modules = Vec::new();
    for module in &result.modules {
        let Some(instance) = doc.modules.iter().find(|instance| instance.id == module.id) else {
            continue;
        };
        let solids: Result<Vec<_>, _> = module
            .board
            .iter()
            .map(|volume| occupied(volume, &module.board_holes, instance.service_clearance))
            .chain(
                module
                    .volumes
                    .iter()
                    .map(|volume| occupied(&volume.geometry, &[], instance.service_clearance)),
            )
            .collect();
        match solids {
            Ok(solids) => modules.push((module.id.clone(), instance.attachment, solids)),
            Err(message) => result.findings.push(Finding {
                id: format!("module/{}/service-envelope", module.id),
                scope: Scope::Case,
                severity: Severity::Error,
                message,
                target_ids: vec![module.id.clone()],
            }),
        }
    }
    for (id, attachment, solids) in &modules {
        let relative_travel = if *attachment == ModuleAttachment::Case {
            travel
        } else {
            0.0
        };
        let contours = solids
            .iter()
            .flat_map(|solid| overlap(solid, &pcb, relative_travel))
            .collect();
        report(
            result,
            board_id,
            format!("module/{id}/host-pcb"),
            vec![id.clone(), board_id.into()],
            "Mounted geometry or required service space intersects the host PCB material. Increase the gap or provide a verified PCB opening.",
            contours,
        );
        for (part_id, body) in &components {
            let contours = solids
                .iter()
                .flat_map(|solid| overlap(solid, body, relative_travel))
                .collect();
            report(
                result,
                board_id,
                format!("module/{id}/host-component/{part_id}"),
                vec![id.clone(), part_id.clone(), board_id.into()],
                "Mounted geometry overlaps a host component, including required service clearance and relative PCB travel. Move the module or increase its surface gap.",
                contours,
            );
        }
    }
    for (index, (a_id, a_attachment, a_solids)) in modules.iter().enumerate() {
        for (b_id, b_attachment, b_solids) in modules.iter().skip(index + 1) {
            let relative_travel = if a_attachment != b_attachment {
                travel
            } else {
                0.0
            };
            let contours = a_solids
                .iter()
                .flat_map(|a| {
                    b_solids
                        .iter()
                        .flat_map(move |b| overlap(a, b, relative_travel))
                })
                .collect();
            report(
                result,
                board_id,
                format!("module/{a_id}/collision/{b_id}"),
                vec![a_id.clone(), b_id.clone(), board_id.into()],
                "Mounted occupied volumes overlap, including required service space and relative board/case travel. Move a module or increase its surface gap.",
                contours,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect_points(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Vec2> {
        vec![
            Vec2 { x: x0, y: y0 },
            Vec2 { x: x1, y: y0 },
            Vec2 { x: x1, y: y1 },
            Vec2 { x: x0, y: y1 },
        ]
    }

    fn rectangle(x0: f64, y0: f64, x1: f64, y1: f64) -> Contour {
        Contour {
            hole: false,
            points: rect_points(x0, y0, x1, y1),
        }
    }

    fn switch_document(parts: Vec<Part>, definitions: Vec<PartDefinition>) -> ProjectDoc {
        let mut doc = ProjectDoc::empty("family", "family");
        doc.boards.push(Board {
            id: "board".into(),
            name: "board".into(),
            outline_ids: vec![],
            part_ids: parts.iter().map(|part| part.id.clone()).collect(),
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        doc.parts = parts;
        doc.definitions = definitions;
        doc
    }

    #[test]
    fn lowered_tray_preserves_module_clearance_at_the_cavity_floor_and_mount() {
        let outer = rect_points(0., 0., 30., 30.);
        let cavity = rect_points(2., 2., 28., 28.);
        let at = Vec2 { x: 10., y: 10. };
        let prepared = PreparedCaseIR {
            revision: 0,
            body: CaseBody {
                role: BodyRole::BottomCase,
                thickness: 2.,
                ops: vec![
                    BodyOp::Extrude {
                        id: "stock".into(),
                        outer: ExactRing::from_polygon(&outer),
                        holes: vec![],
                        z_min: 0.,
                        z_max: 8.,
                        semantic: None,
                    },
                    BodyOp::SubtractPrism {
                        id: "cavity:0".into(),
                        ring: ExactRing::from_polygon(&cavity),
                        z_min: 2.,
                        z_max: 8.,
                        semantic: None,
                    },
                    BodyOp::UnionCylinder {
                        id: "boss:post".into(),
                        at,
                        radius: 3.,
                        z_min: 2.,
                        z_max: 5.,
                        semantic: None,
                    },
                    BodyOp::SubtractCylinder {
                        id: "hole:post".into(),
                        at,
                        radius: 1.,
                        z_min: 0.,
                        z_max: 8.,
                        semantic: None,
                    },
                ],
                ..CaseBody::default()
            },
            regions: vec![PreparedCaseRegion {
                outer,
                holes: vec![],
            }],
        };
        let details = BodyDetails::new(&prepared);
        for (x, y, z, blocked) in [
            (20., 20., 3., false), // inside the cavity
            (20., 20., 1., true),  // in the floor
            (10., 10., 3., false), // inside the drill
            (12., 10., 3., true),  // in the boss
            (12., 10., 6., false), // above the boss
        ] {
            let solid = Solid {
                contours: vec![Contour {
                    points: rect_points(x - 0.2, y - 0.2, x + 0.2, y + 0.2),
                    hole: false,
                }],
                z,
                height: 0.5,
            };
            let solids = std::slice::from_ref(&solid);
            assert_eq!(
                !case_overlaps(&details, solids, 0.).is_empty(),
                blocked,
                "{x}, {y}, {z}"
            );
        }
    }

    #[test]
    fn attach_case_supports_emits_boss_and_drill_ops() {
        use crate::case::plate_case_ir;

        let at = Vec2 { x: 10., y: 10. };
        let mut body = plate_case_ir(
            0,
            "bottom",
            "bottom",
            "board",
            Some(-6.0),
            2.0,
            vec![rectangle(0., 0., 30., 30.)],
        );
        body.body.role = BodyRole::BottomCase;
        body.body.pcb_source = Some(crate::model::CasePcbSource {
            contours: vec![],
            slots: vec![],
            drills: vec![],
        });
        body.body.ops.push(BodyOp::Extrude {
            id: "shell-stock:0".into(),
            outer: ExactRing::from_polygon(&rectangle(0., 0., 30., 30.).points),
            holes: vec![],
            z_min: -6.0,
            z_max: 2.0,
            semantic: None,
        });
        let mut bodies = vec![body];
        let module = ResolvedModule {
            id: "mod".into(),
            definition_id: "def".into(),
            at,
            rotation: 0.0,
            midplane_z: 0.0,
            flipped: false,
            board: vec![],
            board_holes: vec![],
            pcb_source: None,
            round_drills: vec![],
            volumes: vec![],
            openings: vec![],
            mounts: vec![MechanicalPcbHole {
                source_id: "m1".into(),
                at,
                diameter: 2.2,
            }],
            mount_supports: vec![ModuleSupportGeometry {
                mount_id: "m1".into(),
                at,
                outer_diameter: 6.0,
                hole_diameter: 2.2,
                z: -4.0,
                height: 3.0,
            }],
            footprints: vec![],
            models: vec![],
            gates: vec![],
        };
        let mut doc = switch_document(vec![], vec![]);
        doc.modules.push(MountedModule {
            id: "mod".into(),
            definition_id: "def".into(),
            host_board_id: "board".into(),
            host_instance_id: None,
            host_face: Side::Front,
            facing_face: Side::Front,
            at,
            rotation: 0.0,
            gap: 0.0,
            attachment: ModuleAttachment::Case,
            detached: false,
            connection: None,
            service_clearance: 0.0,
            mount_supports: vec![],
        });
        let (findings, _) = attach_case_supports(&doc, "board", &[module], &mut bodies);
        assert!(findings.is_empty(), "{findings:?}");
        let ops = &bodies[0].body.ops;
        assert!(
            matches!(
                ops.iter().find(|op| op.id() == "boss:module:mod:m1"),
                Some(BodyOp::UnionCylinder {
                    z_min,
                    z_max,
                    radius,
                    ..
                }) if (*z_min, *z_max, *radius) == (-4.0, -1.0, 3.0)
            ),
            "boss union on the floor plane: {ops:?}"
        );
        assert!(
            matches!(
                ops.iter().find(|op| op.id() == "hole:module:mod:m1"),
                Some(BodyOp::SubtractCylinder {
                    z_min,
                    z_max,
                    radius,
                    ..
                }) if (*z_min, *z_max, *radius) == (-6.0, 2.0, 1.1)
            ),
            "bore through the stock: {ops:?}"
        );
    }

    #[test]
    fn attach_case_supports_hangs_boss_from_lid_shell_roof() {
        use crate::case::plate_case_ir;

        let at = Vec2 { x: 10., y: 10. };
        let mut body = plate_case_ir(
            0,
            "plate",
            "plate",
            "board",
            Some(-4.0),
            2.0,
            vec![rectangle(0., 0., 30., 30.)],
        );
        // Integrated plate lid: wall height = 6.0, roof slab = [2.0, 4.0].
        // Boss hangs from roof underside z = -4.0 + 6.0 - 3.0 = -1.0.
        body.body.ops.push(BodyOp::Extrude {
            id: "shell-stock:0".into(),
            outer: ExactRing::from_polygon(&rectangle(0., 0., 30., 30.).points),
            holes: vec![],
            z_min: -4.0,
            z_max: 4.0,
            semantic: None,
        });
        let mut bodies = vec![body];
        let module = ResolvedModule {
            id: "mod".into(),
            definition_id: "def".into(),
            at,
            rotation: 0.0,
            midplane_z: 0.0,
            flipped: false,
            board: vec![],
            board_holes: vec![],
            pcb_source: None,
            round_drills: vec![],
            volumes: vec![],
            openings: vec![],
            mounts: vec![MechanicalPcbHole {
                source_id: "m1".into(),
                at,
                diameter: 2.2,
            }],
            mount_supports: vec![ModuleSupportGeometry {
                mount_id: "m1".into(),
                at,
                outer_diameter: 6.0,
                hole_diameter: 2.2,
                z: -1.0,
                height: 3.0,
            }],
            footprints: vec![],
            models: vec![],
            gates: vec![],
        };
        let mut doc = switch_document(vec![], vec![]);
        doc.modules.push(MountedModule {
            id: "mod".into(),
            definition_id: "def".into(),
            host_board_id: "board".into(),
            host_instance_id: None,
            host_face: Side::Front,
            facing_face: Side::Front,
            at,
            rotation: 0.0,
            gap: 0.0,
            attachment: ModuleAttachment::Case,
            detached: false,
            connection: None,
            service_clearance: 0.0,
            mount_supports: vec![],
        });
        let (findings, _) = attach_case_supports(&doc, "board", &[module], &mut bodies);
        assert!(findings.is_empty(), "{findings:?}");
        let ops = &bodies[0].body.ops;
        assert!(
            matches!(
                ops.iter().find(|op| op.id() == "boss:module:mod:m1"),
                Some(BodyOp::UnionCylinder {
                    z_min,
                    z_max,
                    radius,
                    ..
                }) if (*z_min, *z_max, *radius) == (-1.0, 2.0, 3.0)
            ),
            "lid boss must hang from roof underside: {ops:?}"
        );
        assert!(
            matches!(
                ops.iter().find(|op| op.id() == "hole:module:mod:m1"),
                Some(BodyOp::SubtractCylinder {
                    z_min,
                    z_max,
                    radius,
                    ..
                }) if (*z_min, *z_max, *radius) == (-4.0, 4.0, 1.1)
            ),
            "lid bore must span stock: {ops:?}"
        );
    }

    #[test]
    fn occupied_grows_the_envelope_by_clearance_without_a_dummy_body() {
        let volume = CaseOpening {
            points: rect_points(0., 0., 10., 10.),
            z: 0.0,
            height: 2.0,
        };
        let solid = occupied(&volume, &[], 1.0).expect("envelope offsets");
        assert_eq!(solid.z, -1.0);
        assert_eq!(solid.height, 4.0);
        assert_eq!(solid.contours.len(), 1);
        let (lo, hi) = crate::geometry2d::iter_bounds(solid.contours[0].points.iter().copied());
        assert!((lo.x + 1.0).abs() < 1e-6, "grows outward: {lo:?}");
        assert!((hi.x - 11.0).abs() < 1e-6, "grows outward: {hi:?}");
        // Sub-millimetre drills collapse under the clearance instead of
        // surviving as slivers.
        let drill = Contour {
            points: rect_points(4., 4., 5., 5.),
            hole: true,
        };
        let solid = occupied(&volume, &[drill], 1.0).expect("envelope offsets");
        assert_eq!(solid.contours.len(), 1);
        assert!(!solid.contours[0].hole);
    }
}
