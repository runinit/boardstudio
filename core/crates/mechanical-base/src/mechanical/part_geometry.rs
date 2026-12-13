//! Per-part footprint geometry and battery space collection.

use super::clearance;
use super::foam::{FoamClearanceCache, add_foam_clearance, fallback_foam_geometry};
use super::profiles::{is_switch_position, supports_both_choc_versions, transform_part_points};
use super::tilt::SlopedUnderside;
use super::types::{MechanicalResolver, builtin_profile};
use crate::geometry2d::{convex_hull as convex_envelope, inside_outline, same_ring};
use crate::hash::sha256_hex;
use crate::model::*;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

#[derive(Clone)]
pub struct PartGeometry {
    pub pcb_reference_contours: Vec<Contour>,
    pub component_volumes: Vec<(String, CaseOpening)>,
    pub profile_openings: Vec<CaseOpening>,
    pub plate_foam_clearances: Vec<Contour>,
    pub bottom_foam_clearances: Vec<Contour>,
}

/// Reports findings for the part under review.
///
/// Every per-part finding names the same part, so the call sites name only
/// the code suffix, severity and message. Sites with bespoke codes use
/// [`PartReporter::report_raw`].
/// The exact [`MechanicalResolver::issue`] contract as a free function so
/// resolver-free paths (see [`collect_part_geometry_inner`]) record
/// identical diagnostics without constructing a resolver.
pub(crate) fn push_finding(
    diagnostics: &mut Vec<Finding>,
    generation_blocked: &mut bool,
    id: &str,
    severity: Severity,
    message: &str,
    targets: Vec<String>,
) {
    if severity == Severity::Error {
        *generation_blocked = true;
    }
    diagnostics.push(Finding {
        id: format!("mechanical:{id}"),
        severity,
        scope: Scope::Case,
        message: message.into(),
        target_ids: targets,
    });
}

struct PartReporter<'r> {
    diagnostics: &'r mut Vec<Finding>,
    generation_blocked: &'r mut bool,
    part_id: &'r str,
}

impl PartReporter<'_> {
    fn report(&mut self, code: &str, severity: Severity, message: &str) {
        let code = format!("{code}:{}", self.part_id);
        self.report_raw(&code, severity, message);
    }

    fn report_raw(&mut self, code: &str, severity: Severity, message: &str) {
        push_finding(
            &mut *self.diagnostics,
            &mut *self.generation_blocked,
            code,
            severity,
            message,
            vec![self.part_id.to_owned()],
        );
    }
}

struct PartGeometryAcc<'a> {
    document: &'a ProjectDoc,
    config: &'a MechanicalConfiguration,
    board: &'a Board,
    datums: super::datums::EnclosureDatums,
    poses: crate::matrix::layout::EvaluatedPartIndex<'a>,
    definitions_by_id: HashMap<&'a str, &'a PartDefinition>,
    profiles_by_def: HashMap<&'a str, &'a MechanicalPartProfile>,
    plate_contours: Vec<Contour>,
    pcb_reference_contours: Vec<Contour>,
    component_volumes: Vec<(String, CaseOpening)>,
    profile_openings: Vec<CaseOpening>,
    plate_foam_clearances: Vec<Contour>,
    bottom_foam_clearances: Vec<Contour>,
    inferred_foam_part_ids: Vec<String>,
    verified_source_hashes: HashMap<&'a str, bool>,
    // Switch footprints repeat identically across rows: validate each profile
    // cutout polygon once per (definition, cutout) instead of per part. The
    // key owns the definition id because the borrowed profile may be a
    // per-part provisional that drops at the end of its iteration.
    opening_validity: HashMap<(String, usize), bool>,
    expanded_foam_cache: FoamClearanceCache,
}

impl<'a> PartGeometryAcc<'a> {
    fn new(
        document: &'a ProjectDoc,
        config: &'a MechanicalConfiguration,
        board: &'a Board,
        contours: &[Contour],
        plate_contours: Vec<Contour>,
    ) -> Self {
        let definitions_by_id = document
            .definitions
            .iter()
            .map(|definition| (definition.id.as_str(), definition))
            .collect();
        let profiles_by_def = config
            .profiles
            .iter()
            .map(|profile| (profile.definition_id.as_str(), profile))
            .collect();
        Self {
            document,
            config,
            board,
            datums: super::datums::EnclosureDatums::solve(super::datums::DatumSolveInput::new(
                config,
                -config.pcb_thickness,
            )),
            poses: crate::matrix::layout::EvaluatedPartIndex::build(document),
            definitions_by_id,
            profiles_by_def,
            plate_contours,
            pcb_reference_contours: contours.to_vec(),
            component_volumes: Vec::new(),
            profile_openings: Vec::new(),
            plate_foam_clearances: Vec::new(),
            bottom_foam_clearances: Vec::new(),
            inferred_foam_part_ids: Vec::new(),
            verified_source_hashes: HashMap::new(),
            opening_validity: HashMap::new(),
            expanded_foam_cache: FoamClearanceCache::default(),
        }
    }

    fn collect_part(
        &mut self,
        part: &Part,
        keepouts: &mut super::keepouts::KeepoutMap,
        diagnostics: &mut Vec<Finding>,
        generation_blocked: &mut bool,
    ) {
        let definition = self
            .definitions_by_id
            .get(part.definition_id.as_str())
            .copied();
        let is_switch = definition.is_some_and(|definition| is_switch_position(part, definition));
        if !part.pose.at.x.is_finite()
            || !part.pose.at.y.is_finite()
            || !part.pose.rotation.is_finite()
        {
            PartReporter {
                diagnostics,
                generation_blocked,
                part_id: &part.id,
            }
            .report(
                "pose",
                Severity::Error,
                "Mechanical part pose must be finite.",
            );
            return;
        }
        // Ticket 12: case prep reads half-frame parts at their evaluated
        // board pose; storage stays within-half. The borrow extends the
        // owned shadow only while a half-frame offset applies.
        let part: &Part = &self.poses.evaluated_part(part);
        let mut reporter = PartReporter {
            diagnostics,
            generation_blocked,
            part_id: &part.id,
        };
        let profile = self
            .profiles_by_def
            .get(part.definition_id.as_str())
            .copied();
        self.collect_part_clearance_and_foam(part, definition, profile, keepouts, &mut reporter);
        let Some(profile) = self.resolve_effective_profile(part, profile, is_switch, &mut reporter)
        else {
            return;
        };
        let mut cutouts = PartCutoutGeometry {
            profile_cutout_count: profile.cutouts.len(),
            polygons: profile.cutouts.clone(),
            pcb_holes: profile.pcb_holes.clone().unwrap_or_default(),
        };
        collect_stabilizer_geometry(
            self.config,
            part,
            definition,
            profile.switch_family,
            is_switch,
            &mut cutouts,
            &mut reporter,
        );
        self.verify_source_hash(&profile, &mut reporter);
        collect_pcb_holes(
            self.document,
            self.board,
            part,
            &cutouts.pcb_holes,
            &mut self.pcb_reference_contours,
            &mut reporter,
        );
        self.collect_clearance_volumes(part, definition, &profile, &mut reporter);
        self.collect_profile_openings_and_clearances(part, &profile, &mut reporter);
        self.collect_plate_cutouts(
            part,
            &profile.definition_id,
            is_switch,
            &cutouts,
            keepouts,
            &mut reporter,
        );
    }

    fn collect_part_clearance_and_foam(
        &mut self,
        part: &Part,
        definition: Option<&PartDefinition>,
        profile: Option<&MechanicalPartProfile>,
        keepouts: &mut super::keepouts::KeepoutMap,
        reporter: &mut PartReporter<'_>,
    ) {
        let offset = clearance::part_z_offset_mm(
            self.document,
            &self.board.id,
            part,
            &self.definitions_by_id,
        );
        if let Err(message) = &offset {
            reporter.report("part-stack", Severity::Error, message);
        }
        if let Some(definition) = definition {
            let volume = offset.ok().and_then(|offset| {
                if profile
                    .and_then(|profile| profile.clearance_volumes.as_ref())
                    .is_some_and(|volumes| !volumes.is_empty())
                {
                    return None;
                }
                clearance::synthesized_component_volume(
                    part,
                    definition,
                    self.config.pcb_thickness,
                    offset,
                )
            });
            super::keepouts::add_part(keepouts, self.config, part, definition, volume.is_some());
            if let Some(volume) = volume {
                self.component_volumes.push((part.id.clone(), volume));
            }
        }
        let explicit_clearances = profile.is_some_and(|profile| {
            profile
                .clearances
                .as_ref()
                .is_some_and(|items| !items.is_empty())
                || profile
                    .clearance_volumes
                    .as_ref()
                    .is_some_and(|items| !items.is_empty())
        });
        if !explicit_clearances
            && (self.config.plate_foam_thickness > 0.0 || self.config.bottom_foam_thickness > 0.0)
        {
            if let Some(definition) = definition {
                if let Some((polygon, source)) = fallback_foam_geometry(part, definition) {
                    let target = if part.side == Side::Back {
                        &mut self.bottom_foam_clearances
                    } else {
                        &mut self.plate_foam_clearances
                    };
                    match add_foam_clearance(
                        target,
                        part,
                        &polygon,
                        self.config.clearance,
                        self.document.revision,
                        &mut self.expanded_foam_cache,
                    ) {
                        Ok(()) if source == CourtyardSource::Inferred => {
                            self.inferred_foam_part_ids.push(part.id.clone());
                        }
                        Ok(()) => {}
                        Err(message) => {
                            reporter.report("foam-approximation", Severity::Error, &message);
                        }
                    }
                } else {
                    reporter.report(
                        "foam-bounds",
                        Severity::Warning,
                        "No courtyard, closed pad bounds, or keycap dimensions are available for a foam clearance; no component model was used to guess one.",
                    );
                }
            } else {
                reporter.report(
                    "foam-bounds",
                    Severity::Warning,
                    "The footprint definition is missing, so no outline-based foam clearance could be generated.",
                );
            }
        }
        if definition.is_some_and(|definition| supports_both_choc_versions(part, definition))
            && profile.and_then(|profile| profile.switch_family)
                == Some(MechanicalSwitchFamily::ChocV1)
            && !self
                .document
                .mechanical
                .iter()
                .flat_map(|config| &config.profiles)
                .any(|profile| {
                    profile.definition_id == part.definition_id && profile.switch_family.is_some()
                })
            && !definition
                .and_then(|definition| definition.mechanical_profile.as_ref())
                .is_some_and(|profile| profile.switch_family.is_some())
        {
            reporter.report(
                "choc-v1-default",
                Severity::Info,
                "This footprint supports both Choc versions. The plate defaults to Choc v1.",
            );
        }
    }

    fn resolve_effective_profile(
        &self,
        part: &Part,
        profile: Option<&'a MechanicalPartProfile>,
        is_switch: bool,
        reporter: &mut PartReporter<'_>,
    ) -> Option<Cow<'a, MechanicalPartProfile>> {
        let (profile, is_provisional) = if is_switch && profile.is_none() {
            reporter.report(
                "provisional-switch-cutout",
                Severity::Warning,
                "Switch has no qualified mechanical profile. Review the provisional 14 × 14 mm cutout.",
            );
            let mut provisional = builtin_profile(
                part.definition_id.clone(),
                MechanicalBuiltinProfile::MxSwitch,
                self.config.plate_to_pcb,
            )
            .ok()?;
            provisional.source = "Provisional 14 × 14 mm switch cutout".into();
            provisional.supported_thickness = None;
            (Cow::Owned(provisional), true)
        } else {
            (Cow::Borrowed(profile?), false)
        };
        let has_access = profile.openings.as_ref().is_some_and(|v| !v.is_empty())
            || profile.clearances.as_ref().is_some_and(|v| !v.is_empty())
            || profile
                .clearance_volumes
                .as_ref()
                .is_some_and(|v| !v.is_empty());
        if (profile.cutouts.is_empty() && (is_switch || !has_access))
            || profile.source.trim().is_empty()
        {
            reporter.report(
                "profile-empty",
                Severity::Error,
                "Mechanical profile requires cutout geometry and source provenance.",
            );
        }
        if !profile.plate_to_pcb.is_finite()
            || ((is_switch || !profile.cutouts.is_empty())
                && (profile.plate_to_pcb - self.config.plate_to_pcb).abs() > 0.001)
        {
            reporter.report(
                "engagement",
                Severity::Error,
                "Selected mechanical profiles have incompatible plate-to-PCB engagement distances.",
            );
        }
        if let Some(range) = profile.supported_thickness {
            if !range.x.is_finite()
                || !range.y.is_finite()
                || range.x <= 0.0
                || range.y < range.x
                || self.config.plate_thickness < range.x
                || self.config.plate_thickness > range.y
            {
                reporter.report(
                    "thickness",
                    Severity::Error,
                    "Plate thickness is outside this profile's supported range.",
                );
            }
        } else if !is_provisional {
            reporter.report(
                "qualification",
                Severity::Warning,
                "Profile plate thickness compatibility has not been qualified.",
            );
        }
        Some(profile)
    }

    fn verify_source_hash(
        &mut self,
        profile: &MechanicalPartProfile,
        reporter: &mut PartReporter<'_>,
    ) {
        if let Some(source) = &profile.source_geometry {
            let valid = if let Some(&cached) = self
                .verified_source_hashes
                .get(profile.definition_id.as_str())
            {
                cached
            } else {
                let computed = sha256_hex(source.text.as_bytes()) == source.sha256;
                if let Some((&key, _)) = self
                    .definitions_by_id
                    .get_key_value(profile.definition_id.as_str())
                {
                    self.verified_source_hashes.insert(key, computed);
                }
                computed
            };
            if !valid {
                reporter.report(
                    "source-hash",
                    Severity::Error,
                    "Mechanical source hash does not match retained source text.",
                );
            }
        }
    }

    fn collect_clearance_volumes(
        &mut self,
        part: &Part,
        definition: Option<&PartDefinition>,
        profile: &MechanicalPartProfile,
        reporter: &mut PartReporter<'_>,
    ) {
        for volume in profile.clearance_volumes.iter().flatten() {
            let surface_frame = definition.is_some_and(|d| {
                d.hardware_profile
                    .as_ref()
                    .is_some_and(|p| p.footprint_surface_volumes)
            });
            let transformed = CaseOpening {
                z: if surface_frame && part.side == Side::Back {
                    -self.config.pcb_thickness - volume.z - volume.height
                } else {
                    volume.z
                },
                height: volume.height,
                points: transform_part_points(part, &volume.points),
            };
            if !crate::geometry2d::is_finite_polygon(&transformed.points)
                || !volume.z.is_finite()
                || !volume.height.is_finite()
                || volume.height <= 0.0
            {
                reporter.report(
                    "clearance-volume",
                    Severity::Error,
                    "Clearance volumes need finite polygons/Z and positive height.",
                );
                continue;
            }
            let volume_bottom = transformed.z;
            let volume_top = transformed.z + transformed.height;
            let plate_foam_top = self.config.plate_foam_thickness;
            if self.config.plate_foam_thickness > 0.0
                && volume_bottom < plate_foam_top
                && volume_top > 0.0
                && let Err(message) = add_foam_clearance(
                    &mut self.plate_foam_clearances,
                    part,
                    &volume.points,
                    self.config.clearance,
                    self.document.revision,
                    &mut self.expanded_foam_cache,
                )
            {
                reporter.report("clearance-volume", Severity::Error, &message);
            }
            if self.config.bottom_foam_thickness > 0.0
                && volume_bottom < self.datums.pcb_bottom
                && volume_top > self.datums.bottom_foam_z
                && let Err(message) = add_foam_clearance(
                    &mut self.bottom_foam_clearances,
                    part,
                    &volume.points,
                    self.config.clearance,
                    self.document.revision,
                    &mut self.expanded_foam_cache,
                )
            {
                reporter.report("clearance-volume", Severity::Error, &message);
            }
            self.component_volumes.push((part.id.clone(), transformed));
        }
    }

    fn collect_profile_openings_and_clearances(
        &mut self,
        part: &Part,
        profile: &MechanicalPartProfile,
        reporter: &mut PartReporter<'_>,
    ) {
        for (opening_index, opening) in profile.openings.iter().flatten().enumerate() {
            let transformed = CaseOpening {
                z: if part.side == Side::Back {
                    -self.config.pcb_thickness - opening.z - opening.height
                } else {
                    opening.z
                },
                height: opening.height,
                points: transform_part_points(part, &opening.points),
            };
            if !transformed.z.is_finite()
                || !transformed.height.is_finite()
                || transformed.height <= 0.0
                || !crate::case::valid_opening_polygon(&transformed.points)
            {
                reporter.report(
                    &format!("profile-opening:{opening_index}"),
                    Severity::Error,
                    "Profile openings need simple in-range polygons, finite Z and positive height.",
                );
            } else {
                self.profile_openings.push(transformed);
            }
        }
        for polygon in profile.clearances.iter().flatten() {
            if !crate::geometry2d::is_finite_polygon(polygon) {
                reporter.report(
                    "clearance",
                    Severity::Error,
                    "Profile clearance geometry must be finite polygons.",
                );
                continue;
            }
            let target = if part.side == Side::Back {
                &mut self.bottom_foam_clearances
            } else {
                &mut self.plate_foam_clearances
            };
            if let Err(message) = add_foam_clearance(
                target,
                part,
                polygon,
                self.config.clearance,
                self.document.revision,
                &mut self.expanded_foam_cache,
            ) {
                reporter.report("clearance", Severity::Error, &message);
            }
            reporter.report(
                "access",
                Severity::Warning,
                "Explicit component clearance is excluded from foam on the component side; case wall access still requires review.",
            );
        }
    }

    fn collect_plate_cutouts(
        &mut self,
        part: &Part,
        definition_id: &str,
        is_switch: bool,
        cutouts: &PartCutoutGeometry,
        keepouts: &mut super::keepouts::KeepoutMap,
        reporter: &mut PartReporter<'_>,
    ) {
        for (index, polygon) in cutouts.polygons.iter().enumerate() {
            // Stabilizer customs appended past `profile_cutout_count` vary per
            // part and must be validated every time; profile cutouts are
            // identical for a definition and validate once.
            let valid = if index < cutouts.profile_cutout_count {
                *self
                    .opening_validity
                    .entry((definition_id.to_owned(), index))
                    .or_insert_with(|| crate::case::valid_opening_polygon(polygon))
            } else {
                crate::case::valid_opening_polygon(polygon)
            };
            if !valid {
                reporter.report(
                    "polygon",
                    Severity::Error,
                    "Mechanical profile has an invalid polygon.",
                );
                continue;
            }
            let cutout = Contour {
                hole: true,
                points: transform_part_points(part, polygon),
            };
            use super::keepouts::KeepoutKind;
            let (kind, z_range) = if index >= cutouts.profile_cutout_count {
                // PCB-mount stabilizer screws/clips protrude below the PCB while
                // housings span up through the plate; reserve the full stack.
                (
                    KeepoutKind::Stabilizer,
                    (self.datums.bottom_z, self.datums.plate_top),
                )
            } else if is_switch {
                (KeepoutKind::SwitchCutout, self.datums.plate_range())
            } else {
                (KeepoutKind::ComponentBody, self.datums.plate_range())
            };
            keepouts.add_with_z(&part.id, kind, cutout.points.clone(), z_range);
            if !self
                .plate_contours
                .iter()
                .any(|existing| same_ring(existing, &cutout))
            {
                self.plate_contours.push(cutout);
            }
        }
    }
}

struct PartCutoutGeometry {
    profile_cutout_count: usize,
    polygons: Vec<Vec<Vec2>>,
    pcb_holes: Vec<MechanicalPcbHole>,
}

fn collect_stabilizer_geometry(
    config: &MechanicalConfiguration,
    part: &Part,
    definition: Option<&PartDefinition>,
    switch_family: Option<MechanicalSwitchFamily>,
    is_switch: bool,
    cutouts: &mut PartCutoutGeometry,
    reporter: &mut PartReporter<'_>,
) {
    let stabilizer = config
        .stabilizers
        .iter()
        .flatten()
        .find(|s| s.part_id == part.id);
    if let Some(stabilizer) = stabilizer {
        if stabilizer.kind == MechanicalStabilizerKind::PlateMount {
            if let Some(custom) = &stabilizer.profile {
                if custom.cutouts.is_empty()
                    || custom.source.trim().is_empty()
                    || !custom.plate_to_pcb.is_finite()
                    || (custom.plate_to_pcb - config.plate_to_pcb).abs() > 0.001
                {
                    reporter.report(
                        "plate-stabilizer",
                        Severity::Error,
                        "Custom plate-mount profile requires source geometry and matching engagement.",
                    );
                } else {
                    let (sin, cos) = stabilizer.rotation.unwrap_or(0.0).to_radians().sin_cos();
                    cutouts.polygons.extend(
                        custom
                            .cutouts
                            .iter()
                            .map(|polygon| crate::geometry2d::rotate_polygon(polygon, sin, cos)),
                    );
                    reporter.report(
                        "custom-stabilizer",
                        Severity::Warning,
                        "Custom plate-mount geometry requires supplier review; compatibility has not been qualified.",
                    );
                }
            } else {
                reporter.report(
                    "plate-stabilizer",
                    Severity::Error,
                    "Plate-mount stabilizer requires an explicit custom profile; PCB-mount geometry cannot substitute.",
                );
            }
        } else if stabilizer.kind == MechanicalStabilizerKind::PcbMount {
            let source = if (stabilizer.units - 2.0).abs() < 0.001 {
                Some(MechanicalBuiltinProfile::MxStab2u)
            } else if (stabilizer.units - 6.25).abs() < 0.001 {
                Some(MechanicalBuiltinProfile::MxStab625u)
            } else {
                None
            };
            if let Some(source) = source {
                match builtin_profile(part.definition_id.clone(), source, config.plate_to_pcb) {
                    Ok(stab) => {
                        let (sin, cos) = stabilizer.rotation.unwrap_or(0.0).to_radians().sin_cos();
                        cutouts.pcb_holes.extend(
                            stab.pcb_holes
                                .unwrap_or_default()
                                .into_iter()
                                .map(|mut hole| {
                                    hole.at = crate::geometry2d::rotate_point(hole.at, sin, cos);
                                    hole
                                }),
                        );
                        cutouts.polygons.extend(
                            stab.cutouts.into_iter().map(|polygon| {
                                crate::geometry2d::rotate_polygon(&polygon, sin, cos)
                            }),
                        );
                    }
                    Err(message) => reporter.report("stabilizer-source", Severity::Error, &message),
                }
            } else {
                reporter.report(
                    "stabilizer-size",
                    Severity::Warning,
                    "No qualified stabilizer profile exists for this key size. Add a custom profile to include its geometry.",
                );
            }
        }
    } else if is_switch
        && part
            .keycap
            .or_else(|| definition.and_then(|definition| definition.keycap))
            .is_some_and(|size| {
                size.x.max(size.y) >= super::rules::wide_key_stabilizer_threshold(switch_family)
            })
    {
        reporter.report(
            "stabilizer-proposal",
            Severity::Warning,
            "Wide keycap needs a stabilizer decision: confirm key units and PCB-mount orientation; no cutout was guessed.",
        );
    }
}

fn collect_pcb_holes(
    document: &ProjectDoc,
    board: &Board,
    part: &Part,
    pcb_holes: &[MechanicalPcbHole],
    pcb_reference_contours: &mut Vec<Contour>,
    reporter: &mut PartReporter<'_>,
) {
    for hole in pcb_holes {
        if !hole.diameter.is_finite()
            || hole.diameter <= 0.0
            || !hole.at.x.is_finite()
            || !hole.at.y.is_finite()
        {
            reporter.report(
                "pcb-hole",
                Severity::Error,
                "PCB hole references require finite positions and positive diameters.",
            );
            continue;
        }
        let at = crate::geometry::part_to_world(hole.at, &part.pose, part.side.clone());
        let r = hole.diameter / 2.0;
        let points = crate::geometry2d::regular_polygon(at, r, r, 64, true);
        let linked = document
            .definitions
            .iter()
            .find(|d| d.id == part.definition_id)
            .is_some_and(|definition| {
                definition.pads.iter().any(|pad| {
                    pad.drill
                        .is_some_and(|diameter| (diameter - hole.diameter).abs() < 0.001)
                        && (pad.at.x - hole.at.x).abs() < 0.001
                        && (pad.at.y - hole.at.y).abs() < 0.001
                })
            });
        if linked {
            pcb_reference_contours.push(Contour { hole: true, points });
        } else {
            let code = format!("pcb-hole-link:{}:{}", part.id, hole.source_id);
            let severity = if board.traces.is_empty() {
                Severity::Warning
            } else {
                Severity::Error
            };
            reporter.report_raw(
                &code,
                severity,
                "Mechanical mounting hole is not linked to a matching electrical PCB hole; the PCB remains unchanged.",
            );
        }
    }
}

pub fn collect_part_geometry(
    resolver: &mut MechanicalResolver<'_>,
    board: &Board,
    contours: &[Contour],
    keepouts: &mut super::keepouts::KeepoutMap,
) -> PartGeometry {
    let (document, config) = (resolver.document, resolver.config);
    let mut plate_contours = std::mem::take(&mut resolver.result.plate_contours);
    let geometry = collect_part_geometry_inner(
        document,
        config,
        board,
        contours,
        keepouts,
        Some(&mut plate_contours),
        &mut resolver.result.diagnostics,
        &mut resolver.result.generation_blocked,
    );
    resolver.result.plate_contours = super::stack::union_plate_cutouts(resolver, plate_contours);
    geometry
}

/// Resolver-free core of [`collect_part_geometry`]: collects part geometry
/// into `keepouts` and returns the [`PartGeometry`], recording diagnostics
/// through `diagnostics`/`generation_blocked`.
///
/// `plate_contours` carries the in-progress plate cutouts: the resolver path
/// passes `Some` so cutouts accumulate onto the assembly's contours, while
/// resolver-free paths (which never read them back) pass `None` to skip the
/// bookkeeping. Plate-cutout unioning stays with the resolver wrapper above
/// so its diagnostics keep their exact order.
#[allow(clippy::too_many_arguments)]
pub(crate) fn collect_part_geometry_inner(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    board: &Board,
    contours: &[Contour],
    keepouts: &mut super::keepouts::KeepoutMap,
    plate_contours: Option<&mut Vec<Contour>>,
    diagnostics: &mut Vec<Finding>,
    generation_blocked: &mut bool,
) -> PartGeometry {
    let mut plate_contours = plate_contours;
    let incoming = plate_contours
        .as_deref_mut()
        .map(std::mem::take)
        .unwrap_or_default();
    let mut acc = PartGeometryAcc::new(document, config, board, contours, incoming);
    let board_parts: HashSet<&str> = board.part_ids.iter().map(String::as_str).collect();
    for part in document
        .parts
        .iter()
        .filter(|part| board_parts.contains(part.id.as_str()))
    {
        acc.collect_part(part, keepouts, diagnostics, generation_blocked);
    }
    let inferred_count = acc.inferred_foam_part_ids.len();
    if inferred_count > 0 {
        let parts = if inferred_count == 1 { "part" } else { "parts" };
        push_finding(
            diagnostics,
            generation_blocked,
            "foam-approximation",
            Severity::Info,
            &format!(
                "Foam clearances use inferred courtyard bounds for {inferred_count} {parts}. To customize, assign a mechanical profile or author a footprint courtyard."
            ),
            acc.inferred_foam_part_ids,
        );
    }
    if let Some(plate) = plate_contours {
        *plate = std::mem::take(&mut acc.plate_contours);
    }
    PartGeometry {
        pcb_reference_contours: acc.pcb_reference_contours,
        component_volumes: acc.component_volumes,
        profile_openings: acc.profile_openings,
        plate_foam_clearances: acc.plate_foam_clearances,
        bottom_foam_clearances: acc.bottom_foam_clearances,
    }
}

pub struct BatterySpace {
    pub height: f64,
    pub foam_exclusions: Vec<Contour>,
}

pub fn resolve_battery_space(
    resolver: &mut MechanicalResolver<'_>,
    contours: &[Contour],
) -> Option<BatterySpace> {
    let config = resolver.config;
    let battery_height = config.battery_height();
    if config
        .battery
        .as_ref()
        .is_some_and(|battery| !battery.angle_deg.is_finite())
    {
        resolver.issue(
            "battery-angle",
            Severity::Error,
            "Battery yaw must be a finite angle in degrees.",
            vec!["battery".into()],
        );
        return None;
    }
    let mut foam_exclusions = Vec::new();
    if let Some(battery) = &config.battery {
        if [battery.size.x, battery.size.y, battery.size.z]
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.0)
        {
            resolver.issue(
                "battery-size",
                Severity::Error,
                "Battery dimensions must be positive finite millimetres.",
                vec!["battery".into()],
            );
            return None;
        }
        let sloped = sloped_plane_for_battery(config, battery);
        let envelope = effective_battery_envelope(battery, sloped.as_ref(), config.clearance);
        if ![
            battery.at.x,
            battery.at.y,
            battery.cable_exit.x,
            battery.cable_exit.y,
        ]
        .iter()
        .all(|v| v.is_finite())
            || !crate::geometry2d::polygon_within_contours(&envelope, contours)
        {
            resolver.issue(
                "battery-containment",
                Severity::Error,
                "Battery envelope lies outside the assembly outline.",
                vec!["battery".into()],
            );
        } else if !inside_outline(battery.cable_exit, contours) {
            resolver.issue(
                "battery-exit-containment",
                Severity::Error,
                "Battery cable exit lies outside the assembly outline.",
                vec!["battery".into()],
            );
        }
        let cable_width = battery.cable_width.unwrap_or(2.0);
        if !cable_width.is_finite() || cable_width <= 0.0 {
            resolver.issue(
                "battery-cable-width",
                Severity::Error,
                "Battery cable clearance width must be positive finite millimetres.",
                vec!["battery".into()],
            );
        } else {
            let access = effective_battery_access_envelope(
                battery,
                sloped.as_ref(),
                envelope,
                cable_width,
                config.clearance,
            );
            if !crate::geometry2d::polygon_within_contours(&access, contours) {
                resolver.issue(
                    "battery-cable-containment",
                    Severity::Error,
                    "Battery cable clearance envelope crosses the assembly outline.",
                    vec!["battery".into()],
                );
            }
            for mount in config
                .mounts
                .iter()
                .chain(config.active_closure_mounts().map(|closure| &closure.mount))
            {
                if mount_hits_battery_access(&access, mount) {
                    resolver.issue(
                        &format!("battery-mount:{}", mount.id),
                        Severity::Error,
                        "Mount overlaps the battery access envelope.",
                        vec!["battery".into(), mount.id.clone()],
                    );
                }
            }
            foam_exclusions.push(Contour {
                points: access,
                hole: true,
            });
            resolver.issue(
                "battery-cable-envelope",
                Severity::Info,
                if battery.cable_width.is_none() {
                    "Bottom foam excludes a conservative battery-to-cable envelope using the default 2 mm cable width; review cable fit."
                } else {
                    "Bottom foam excludes a conservative battery-to-cable envelope using the configured cable width."
                },
                vec!["battery".into(), "bottom-foam".into()],
            );
        }
        resolver.issue(
            "battery-fit",
            Severity::Warning,
            "Battery envelope and cable exit require mechanical fit review; retention features are not generated.",
            vec!["battery".into()],
        );
    }
    Some(BatterySpace {
        height: battery_height,
        foam_exclusions,
    })
}

/// Battery-local axes `(x_axis, y_axis)` for a yaw in degrees.
///
/// The zero-angle fast path returns the exact world axes so legacy,
/// unrotated cells keep bit-identical geometry.
pub fn battery_local_frame(angle_deg: f64) -> (Vec2, Vec2) {
    if angle_deg == 0.0 {
        return (Vec2 { x: 1.0, y: 0.0 }, Vec2 { x: 0.0, y: 1.0 });
    }
    let (sin, cos) = angle_deg.to_radians().sin_cos();
    (Vec2 { x: cos, y: sin }, Vec2 { x: -sin, y: cos })
}

/// The cable exit for `battery` after rotating its cell by `next_angle_deg`,
/// keeping the exit rigidly attached to the cell.
pub fn rotated_battery_exit(battery: &MechanicalBattery, next_angle_deg: f64) -> Vec2 {
    let delta = next_angle_deg - battery.angle_deg;
    if delta == 0.0 {
        return battery.cable_exit;
    }
    let rel = Vec2 {
        x: battery.cable_exit.x - battery.at.x,
        y: battery.cable_exit.y - battery.at.y,
    };
    let (sin, cos) = delta.to_radians().sin_cos();
    let rot = crate::geometry2d::rotate_point(rel, sin, cos);
    Vec2 {
        x: battery.at.x + rot.x,
        y: battery.at.y + rot.y,
    }
}

/// The four edge exits a rotated cell evaluates for cable routing, in the
/// placement order: `+x`, `-x`, `+y`, `-y`, each `stub_mm` beyond its edge.
pub fn battery_edge_exits(at: Vec2, size: Vec2, angle_deg: f64, stub_mm: f64) -> [Vec2; 4] {
    let (hx, hy) = (size.x / 2.0, size.y / 2.0);
    let (x_axis, y_axis) = battery_local_frame(angle_deg);
    [
        Vec2 {
            x: hx + stub_mm,
            y: 0.0,
        },
        Vec2 {
            x: -hx - stub_mm,
            y: 0.0,
        },
        Vec2 {
            x: 0.0,
            y: hy + stub_mm,
        },
        Vec2 {
            x: 0.0,
            y: -hy - stub_mm,
        },
    ]
    .map(|offset| Vec2 {
        x: at.x + x_axis.x * offset.x + y_axis.x * offset.y,
        y: at.y + x_axis.y * offset.x + y_axis.y * offset.y,
    })
}

pub fn battery_envelope(battery: &MechanicalBattery, margin: f64) -> Vec<Vec2> {
    let hx = battery.size.x / 2.0 + margin;
    let hy = battery.size.y / 2.0 + margin;
    if battery.angle_deg == 0.0 {
        return crate::geometry2d::rect_corners(
            Vec2 {
                x: battery.at.x - hx,
                y: battery.at.y - hy,
            },
            Vec2 {
                x: battery.at.x + hx,
                y: battery.at.y + hy,
            },
        )
        .to_vec();
    }
    let (x_axis, y_axis) = battery_local_frame(battery.angle_deg);
    [
        Vec2 { x: -hx, y: -hy },
        Vec2 { x: hx, y: -hy },
        Vec2 { x: hx, y: hy },
        Vec2 { x: -hx, y: hy },
    ]
    .map(|local| Vec2 {
        x: battery.at.x + x_axis.x * local.x + y_axis.x * local.y,
        y: battery.at.y + x_axis.y * local.x + y_axis.y * local.y,
    })
    .to_vec()
}

fn push_cable_exit_box(access_points: &mut Vec<Vec2>, at: Vec2, angle_deg: f64, clearance: f64) {
    if angle_deg == 0.0 {
        access_points.extend(crate::geometry2d::rect_corners(
            Vec2 {
                x: at.x - clearance,
                y: at.y - clearance,
            },
            Vec2 {
                x: at.x + clearance,
                y: at.y + clearance,
            },
        ));
    } else {
        let (x_axis, y_axis) = battery_local_frame(angle_deg);
        for local in [
            Vec2 {
                x: -clearance,
                y: -clearance,
            },
            Vec2 {
                x: clearance,
                y: -clearance,
            },
            Vec2 {
                x: clearance,
                y: clearance,
            },
            Vec2 {
                x: -clearance,
                y: clearance,
            },
        ] {
            access_points.push(Vec2 {
                x: at.x + x_axis.x * local.x + y_axis.x * local.y,
                y: at.y + x_axis.y * local.x + y_axis.y * local.y,
            });
        }
    }
}

fn battery_access_envelope(
    battery: &MechanicalBattery,
    mut access_points: Vec<Vec2>,
    cable_width: f64,
    margin: f64,
) -> Vec<Vec2> {
    let clearance = cable_width / 2.0 + margin;
    push_cable_exit_box(
        &mut access_points,
        battery.cable_exit,
        battery.angle_deg,
        clearance,
    );
    convex_envelope(access_points)
}

/// Whether a mount's boss (or hole) reaches into a battery access polygon.
pub fn mount_hits_battery_access(access: &[Vec2], mount: &Mount) -> bool {
    let radius = mount.boss_diameter.unwrap_or(mount.hole_diameter) / 2.;
    boardstudio_contracts::polygon_contains(access, mount.at)
        || super::keepouts::edge_distance(access, mount.at) < radius
}

/// The cable exit for `battery` resized to `size`, kept on the same cell edge.
///
/// An exit past one edge keeps its stub length beyond that edge and its offset
/// along it (clamped to the new edge); an exit inside the cell is left alone.
/// Rotated cells clamp in their own local frame and rotate back.
pub fn resized_battery_exit(battery: &MechanicalBattery, size: Vec3) -> Vec2 {
    let offset = Vec2 {
        x: battery.cable_exit.x - battery.at.x,
        y: battery.cable_exit.y - battery.at.y,
    };
    if battery.angle_deg == 0.0 {
        return cell_edge_exit(offset, battery.size, size).map_or(battery.cable_exit, |exit| {
            Vec2 {
                x: battery.at.x + exit.x,
                y: battery.at.y + exit.y,
            }
        });
    }
    let (x_axis, y_axis) = battery_local_frame(battery.angle_deg);
    let local_offset = Vec2 {
        x: offset.x * x_axis.x + offset.y * x_axis.y,
        y: offset.x * y_axis.x + offset.y * y_axis.y,
    };
    cell_edge_exit(local_offset, battery.size, size).map_or(battery.cable_exit, |exit| Vec2 {
        x: battery.at.x + x_axis.x * exit.x + y_axis.x * exit.y,
        y: battery.at.y + x_axis.y * exit.x + y_axis.y * exit.y,
    })
}

/// Cell-local edge clamp shared by axis-aligned and rotated exits.
fn cell_edge_exit(offset: Vec2, old_size: Vec3, new_size: Vec3) -> Option<Vec2> {
    let (hx, hy) = (old_size.x / 2.0, old_size.y / 2.0);
    let (beyond_x, beyond_y) = (offset.x.abs() - hx, offset.y.abs() - hy);
    if beyond_x <= 0.0 && beyond_y <= 0.0 {
        return None;
    }
    let (nx, ny) = (new_size.x / 2.0, new_size.y / 2.0);
    Some(if beyond_x >= beyond_y {
        Vec2 {
            x: offset.x.signum() * (nx + beyond_x),
            y: offset.y.clamp(-ny, ny),
        }
    } else {
        Vec2 {
            x: offset.x.clamp(-nx, nx),
            y: offset.y.signum() * (ny + beyond_y),
        }
    })
}

/// The battery's cell-and-cable keepout polygon, `margin` mm clear of the cell.
pub fn battery_keepout(battery: &MechanicalBattery, margin: f64) -> Vec<Vec2> {
    let envelope = battery_envelope(battery, margin);
    battery_access_envelope(
        battery,
        envelope,
        battery.cable_width.unwrap_or(2.0),
        margin,
    )
}

/// Returns the sloped underside unit plane when `battery` is recessed and configured
/// to follow a supported underside tilt. The orientation and XY projection depend only
/// on tilt angles, so dummy XY bounds are used safely.
pub fn sloped_plane_for_battery(
    config: &MechanicalConfiguration,
    battery: &MechanicalBattery,
) -> Option<SlopedUnderside> {
    (battery.recess_in_wedge
        && battery.follow_underside
        && SlopedUnderside::supports_wedge_recess(config))
    .then(|| {
        SlopedUnderside::from_tilt_angles(
            config.exterior_profile.typing_angle_deg,
            config.exterior_profile.tenting_angle_deg,
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 1.0, y: 1.0 },
            0.0,
        )
    })
    .flatten()
}

/// Offsets a convex 2D polygon outward by `margin` mm via edge-line intersections.
fn expand_convex_polygon(hull: &[Vec2], margin: f64) -> Vec<Vec2> {
    if !margin.is_finite() || margin <= 0.0 || hull.len() < 3 {
        return hull.to_vec();
    }
    let mut pts = Vec::with_capacity(hull.len());
    for &p in hull {
        let duplicate = pts
            .last()
            .is_some_and(|prev: &Vec2| (p.x - prev.x).hypot(p.y - prev.y) <= 1e-9);
        if !duplicate {
            pts.push(p);
        }
    }
    if pts.len() >= 2
        && let (Some(&first), Some(&last)) = (pts.first(), pts.last())
        && (first.x - last.x).hypot(first.y - last.y) <= 1e-9
    {
        pts.pop();
    }
    let n = pts.len();
    if n < 3 {
        return hull.to_vec();
    }
    if boardstudio_contracts::polygon_signed_area(&pts) < 0.0 {
        pts.reverse();
    }
    let mut normals = Vec::with_capacity(n);
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let len = dx.hypot(dy);
        if len <= 1e-12 {
            return hull.to_vec();
        }
        // CCW edge: outward unit normal points right of `(dx, dy)`.
        normals.push(Vec2 {
            x: dy / len,
            y: -dx / len,
        });
    }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let v = pts[i];
        let n_prev = normals[(i + n - 1) % n];
        let n_curr = normals[i];
        let det = n_prev.x * n_curr.y - n_prev.y * n_curr.x;
        if det.abs() > 1e-6 {
            let d_prev = n_prev.x * v.x + n_prev.y * v.y + margin;
            let d_curr = n_curr.x * v.x + n_curr.y * v.y + margin;
            out.push(Vec2 {
                x: (d_prev * n_curr.y - n_prev.y * d_curr) / det,
                y: (n_prev.x * d_curr - d_prev * n_curr.x) / det,
            });
        } else {
            out.push(Vec2 {
                x: v.x + n_curr.x * margin,
                y: v.y + n_curr.y * margin,
            });
        }
    }
    out
}

/// Exact 2D convex shadow of all 8 corners of a sloped battery cell, expanded by `margin`.
pub fn sloped_battery_envelope(
    battery: &MechanicalBattery,
    sloped: &SlopedUnderside,
    margin: f64,
) -> Vec<Vec2> {
    let pose = sloped.battery_pose_on_floor(battery, 0.0);
    let hx = battery.size.x / 2.0;
    let hy = battery.size.y / 2.0;
    let hz = battery.size.z / 2.0;
    let mut corners = Vec::with_capacity(8);
    for sx in [-1.0, 1.0] {
        for sy in [-1.0, 1.0] {
            for sz in [-1.0, 1.0] {
                let p = pose.transform_point(Vec3 {
                    x: sx * hx,
                    y: sy * hy,
                    z: sz * hz,
                });
                corners.push(Vec2 { x: p.x, y: p.y });
            }
        }
    }
    let hull = convex_envelope(corners);
    expand_convex_polygon(&hull, margin)
}

/// Battery body envelope accounting for underside tilt when `sloped` is active.
pub fn effective_battery_envelope(
    battery: &MechanicalBattery,
    sloped: Option<&SlopedUnderside>,
    margin: f64,
) -> Vec<Vec2> {
    match sloped {
        Some(plane) => sloped_battery_envelope(battery, plane, margin),
        None => battery_envelope(battery, margin),
    }
}

fn effective_battery_access_envelope(
    battery: &MechanicalBattery,
    sloped: Option<&SlopedUnderside>,
    mut access_points: Vec<Vec2>,
    cable_width: f64,
    margin: f64,
) -> Vec<Vec2> {
    if let Some(plane) = sloped {
        let rel = Vec2 {
            x: battery.cable_exit.x - battery.at.x,
            y: battery.cable_exit.y - battery.at.y,
        };
        let (ux, uy) = battery_local_frame(battery.angle_deg);
        let lx = rel.x * ux.x + rel.y * ux.y;
        let ly = rel.x * uy.x + rel.y * uy.y;
        let posed = plane
            .battery_pose_on_floor(battery, 0.0)
            .transform_point(Vec3 {
                x: lx,
                y: ly,
                z: 0.0,
            });
        let clearance = cable_width / 2.0 + margin;
        push_cable_exit_box(
            &mut access_points,
            Vec2 {
                x: posed.x,
                y: posed.y,
            },
            battery.angle_deg,
            clearance,
        );
    }
    battery_access_envelope(battery, access_points, cable_width, margin)
}

/// Cell-and-cable keepout accounting for underside tilt when `sloped` is active.
pub fn effective_battery_keepout(
    battery: &MechanicalBattery,
    sloped: Option<&SlopedUnderside>,
    margin: f64,
) -> Vec<Vec2> {
    let envelope = effective_battery_envelope(battery, sloped, margin);
    effective_battery_access_envelope(
        battery,
        sloped,
        envelope,
        battery.cable_width.unwrap_or(2.0),
        margin,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::battery as battery_fixture;

    fn close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "expected {expected}, got {actual}"
        );
    }

    fn cell(angle_deg: f64) -> MechanicalBattery {
        MechanicalBattery {
            at: Vec2 { x: 1.0, y: 2.0 },
            cable_exit: Vec2 { x: 21.0, y: 2.0 },
            size: Vec3 {
                x: 20.0,
                y: 10.0,
                z: 6.0,
            },
            cable_width: Some(2.0),
            angle_deg,
            recess_in_wedge: true,
            follow_underside: false,
            preset: None,
        }
    }

    #[test]
    fn local_frame_is_exact_identity_at_zero_and_orthonormal_when_rotated() {
        assert_eq!(
            battery_local_frame(0.0),
            (Vec2 { x: 1.0, y: 0.0 }, Vec2 { x: 0.0, y: 1.0 },)
        );
        let (x_axis, y_axis) = battery_local_frame(90.0);
        close(x_axis.x, 0.0);
        close(x_axis.y, 1.0);
        close(y_axis.x, -1.0);
        close(y_axis.y, 0.0);
        let (x_axis, y_axis) = battery_local_frame(30.0);
        let theta = 30.0f64.to_radians();
        close(x_axis.x, theta.cos());
        close(x_axis.y, theta.sin());
        close(y_axis.x, -theta.sin());
        close(y_axis.y, theta.cos());
    }

    #[test]
    fn edge_exits_keep_placement_order_and_rotate_with_the_cell() {
        let at = Vec2 { x: 1.0, y: 2.0 };
        let size = Vec2 { x: 20.0, y: 10.0 };
        let straight = battery_edge_exits(at, size, 0.0, 2.0);
        assert_eq!(
            straight,
            [
                Vec2 { x: 13.0, y: 2.0 },
                Vec2 { x: -11.0, y: 2.0 },
                Vec2 { x: 1.0, y: 9.0 },
                Vec2 { x: 1.0, y: -5.0 },
            ]
        );
        let rotated = battery_edge_exits(at, size, 90.0, 2.0);
        close(rotated[0].x, 1.0);
        close(rotated[0].y, 14.0);
        close(rotated[1].x, 1.0);
        close(rotated[1].y, -10.0);
        close(rotated[2].x, -6.0);
        close(rotated[2].y, 2.0);
        close(rotated[3].x, 8.0);
        close(rotated[3].y, 2.0);
    }

    #[test]
    fn rotated_envelope_matches_the_rotated_cell_corners() {
        let mut battery = cell(0.0);
        assert_eq!(
            battery_envelope(&battery, 0.0),
            crate::geometry2d::rect_corners(Vec2 { x: -9.0, y: -3.0 }, Vec2 { x: 11.0, y: 7.0 },)
                .to_vec()
        );
        battery.angle_deg = 90.0;
        let envelope = battery_envelope(&battery, 0.0);
        for (actual, expected) in envelope.iter().zip([
            Vec2 { x: 6.0, y: -8.0 },
            Vec2 { x: 6.0, y: 12.0 },
            Vec2 { x: -4.0, y: 12.0 },
            Vec2 { x: -4.0, y: -8.0 },
        ]) {
            close(actual.x, expected.x);
            close(actual.y, expected.y);
        }
    }

    #[test]
    fn rotated_battery_exit_rotates_the_exit_about_the_cell() {
        let mut battery = cell(0.0);
        battery.at = Vec2 { x: 0.0, y: 0.0 };
        battery.cable_exit = Vec2 { x: 12.0, y: 0.0 };
        assert_eq!(
            rotated_battery_exit(&battery, 0.0),
            Vec2 { x: 12.0, y: 0.0 }
        );
        let rotated = rotated_battery_exit(&battery, 90.0);
        close(rotated.x, 0.0);
        close(rotated.y, 12.0);
        battery.angle_deg = 90.0;
        close(rotated_battery_exit(&battery, 90.0).x, 12.0);
        close(rotated_battery_exit(&battery, 90.0).y, 0.0);
    }

    #[test]
    fn resized_battery_exit_keeps_the_same_cell_edge_after_rotation() {
        let mut battery = cell(0.0);
        battery.at = Vec2 { x: 0.0, y: 0.0 };
        battery.cable_exit = Vec2 { x: 12.0, y: 0.0 };
        let resized = Vec3 {
            x: 30.0,
            y: 10.0,
            z: 6.0,
        };
        let axis_aligned = resized_battery_exit(&battery, resized);
        close(axis_aligned.x, 17.0);
        close(axis_aligned.y, 0.0);
        battery.angle_deg = 90.0;
        battery.cable_exit = Vec2 { x: 0.0, y: 12.0 };
        let rotated = resized_battery_exit(&battery, resized);
        close(rotated.x, 0.0);
        close(rotated.y, 17.0);
        battery.cable_exit = Vec2 { x: 1.0, y: 2.0 };
        assert_eq!(
            resized_battery_exit(&battery, resized),
            Vec2 { x: 1.0, y: 2.0 }
        );
    }

    #[test]
    fn rotated_keepout_uses_world_cable_exit_and_a_convex_envelope() {
        let mut battery = battery_fixture();
        battery.angle_deg = 45.0;
        battery.cable_exit = Vec2 { x: 40.0, y: 3.0 };
        let keepout = battery_keepout(&battery, 0.4);
        assert!(keepout.len() >= 4);
        assert!(crate::geometry2d::polygon_within_contours(
            &keepout,
            &[Contour {
                hole: false,
                points: crate::test_support::rect_points(-200.0, -200.0, 200.0, 200.0),
            }]
        ));
        let (_, max) = crate::geometry2d::points_bounds(&keepout);
        assert!(max.x >= 40.4);
        assert!(max.y >= 3.4);
    }

    #[test]
    fn sloped_battery_envelope_and_keepout_enclose_all_eight_tilted_corners() {
        let margin = 0.3;
        let assert_encloses = |typing_deg: f64, tenting_deg: f64, angle_deg: f64| {
            let mut battery = battery_fixture();
            battery.angle_deg = angle_deg;
            battery.follow_underside = true;
            let sloped = SlopedUnderside::from_tilt_angles(
                typing_deg,
                tenting_deg,
                Vec2 { x: 0.0, y: 0.0 },
                Vec2 { x: 100.0, y: 60.0 },
                0.0,
            )
            .expect("tilted plane");
            let env = sloped_battery_envelope(&battery, &sloped, margin);
            let keepout = effective_battery_keepout(&battery, Some(&sloped), margin);
            let pose = sloped.battery_pose_on_floor(&battery, 0.0);
            for poly in [&env, &keepout] {
                for sx in [-1.0, 1.0] {
                    for sy in [-1.0, 1.0] {
                        for sz in [-1.0, 1.0] {
                            let corner = pose.transform_point(Vec3 {
                                x: sx * battery.size.x / 2.0,
                                y: sy * battery.size.y / 2.0,
                                z: sz * battery.size.z / 2.0,
                            });
                            let xy = Vec2 {
                                x: corner.x,
                                y: corner.y,
                            };
                            assert!(
                                boardstudio_contracts::polygon_contains(poly, xy),
                                "tilted ({typing_deg}, {tenting_deg}, yaw {angle_deg}) corner {xy:?} outside polygon"
                            );
                            let dist = crate::geometry2d::point_ring_distance(xy, poly);
                            assert!(
                                dist >= margin - 1e-6,
                                "tilted ({typing_deg}, {tenting_deg}, yaw {angle_deg}) corner {xy:?} distance {dist} < {margin}"
                            );
                        }
                    }
                }
            }
        };

        assert_encloses(6.0, 0.0, 0.0);
        assert_encloses(0.0, 10.0, 0.0);
        assert_encloses(0.0, -10.0, 0.0);
        assert_encloses(6.0, 8.0, 30.0);

        let battery = battery_fixture();
        assert_eq!(
            effective_battery_envelope(&battery, None, margin),
            battery_envelope(&battery, margin)
        );
        assert_eq!(
            effective_battery_keepout(&battery, None, margin),
            battery_keepout(&battery, margin)
        );
    }

    #[test]
    fn effective_battery_access_envelope_rotates_cable_exit_box_with_yaw() {
        let mut battery = battery_fixture();
        // Zero height collapses the 8 tilted corners onto the 4 planar corners so
        // this test isolates the cable-exit clearance box orientation at 45 deg yaw.
        battery.size.z = 0.0;
        battery.follow_underside = true;
        battery.recess_in_wedge = true;
        battery.angle_deg = 45.0;
        let (x_axis, _) = battery_local_frame(battery.angle_deg);
        battery.cable_exit = Vec2 {
            x: battery.at.x + x_axis.x * (battery.size.x / 2.0 + 4.0),
            y: battery.at.y + x_axis.y * (battery.size.x / 2.0 + 4.0),
        };
        let tiny_slope = SlopedUnderside::from_tilt_angles(
            0.001,
            0.0,
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 100.0, y: 100.0 },
            0.0,
        )
        .expect("tiny slope");
        let sloped_keepout = effective_battery_keepout(&battery, Some(&tiny_slope), 0.5);
        let flat_keepout = battery_keepout(&battery, 0.5);
        let area = |pts: &[Vec2]| boardstudio_contracts::polygon_signed_area(pts).abs();
        assert!(
            (area(&sloped_keepout) - area(&flat_keepout)).abs() < 1e-3,
            "sloped cable exit box at 45 deg should match rotated flat keepout area: sloped={} flat={}",
            area(&sloped_keepout),
            area(&flat_keepout),
        );
    }
}
