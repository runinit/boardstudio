//! Per-part footprint geometry and battery space collection.

use super::clearance;
use super::foam::{FoamClearanceCache, add_foam_clearance, fallback_foam_geometry};
use super::profiles::{is_switch_position, supports_both_choc_versions, transform_part_points};
use super::types::{MechanicalResolver, builtin_profile, push_finding};
use crate::geometry2d::same_ring;
use crate::hash::sha256_hex;
use crate::model::*;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

#[derive(Clone)]
pub struct PartGeometry {
    pub pcb_reference_contours: Vec<Contour>,
    pub component_volumes: Vec<(String, CaseOpening)>,
    pub component_volume_purposes: Vec<ObstaclePurpose>,
    pub profile_openings: Vec<CaseOpening>,
    pub plate_foam_clearances: Vec<Contour>,
    pub bottom_foam_clearances: Vec<Contour>,
}

/// Typed obstacle purpose classification for a component body with a known 3D
/// envelope (synthesized or authored `clearance_volumes`).
pub(crate) fn classify_component_body_purpose(
    part: &Part,
    definition: &PartDefinition,
    effective_profile: Option<&MechanicalPartProfile>,
) -> ObstaclePurpose {
    let top_interfaces = super::clearance::resolve_top_interfaces(part, definition);
    let has_physical_bottom_interface = top_interfaces.iter().any(|interface| {
        matches!(
            (&part.side, interface.face),
            (Side::Front, TopInterfaceFace::Bottom) | (Side::Back, TopInterfaceFace::Top)
        )
    });
    if matches!(
        definition.kind,
        PartKind::Connector | PartKind::Encoder | PartKind::Utility
    ) || definition.input_profile.is_some()
        || has_physical_bottom_interface
    {
        return ObstaclePurpose::Protected;
    }
    if let Some(purpose) = effective_profile.and_then(|profile| profile.underside_purpose) {
        return purpose;
    }
    let has_port_interfaces = !definition.port_interfaces.is_empty()
        || !super::ports::registry_port_interfaces(part, definition).is_empty();
    let has_profile_openings = effective_profile
        .and_then(|profile| profile.openings.as_ref())
        .is_some_and(|openings| !openings.is_empty());
    if definition.kind == PartKind::Passive
        && !has_port_interfaces
        && top_interfaces.is_empty()
        && !has_profile_openings
        && definition.input_profile.is_none()
    {
        return ObstaclePurpose::Stackable;
    }
    if matches!(definition.kind, PartKind::Controller | PartKind::Switch) {
        return ObstaclePurpose::Protected;
    }
    ObstaclePurpose::Unknown(UnknownObstacleReason::AmbiguousPurpose)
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
            self.diagnostics,
            self.generation_blocked,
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
    component_volume_purposes: Vec<ObstaclePurpose>,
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
            component_volume_purposes: Vec::new(),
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
        // Wave 1A: one unified mount resolution per placed part feeds the
        // synthesized envelope, the authored stack shift, and the socket
        // occupancy below. Parts with missing definitions resolve part-only
        // for stack diagnostics inside `collect_part_clearance_and_foam`.
        let mount = definition.map(|definition| {
            super::part_mount::resolve_part_mount_typed(
                self.document,
                &self.board.id,
                part,
                definition,
                &self.definitions_by_id,
                self.config.pcb_thickness,
            )
        });
        // Authored volumes ride the unified socket/stack offset like
        // synthesized envelopes (Top shifts up, Bottom shifts down). Unset
        // and Direct mounts shift by zero, preserving legacy datums.
        let stack_shift = mount
            .as_ref()
            .and_then(|resolved| resolved.as_ref().ok())
            .map(|resolved| {
                let top = resolved.mounting_face() == super::keepouts::Band::PcbTop;
                if top {
                    resolved.board_offset_mm()
                } else {
                    -resolved.board_offset_mm()
                }
            })
            .unwrap_or(0.0);
        self.collect_part_clearance_and_foam(
            part,
            definition,
            mount.as_ref(),
            profile,
            keepouts,
            &mut reporter,
        );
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
            self.board,
            part,
            definition,
            &cutouts.pcb_holes,
            &mut self.pcb_reference_contours,
            &mut reporter,
        );
        self.collect_clearance_volumes(part, definition, &profile, stack_shift, &mut reporter);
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

    fn record_foam_clearance(
        &mut self,
        part: &Part,
        polygon: &[Vec2],
        bottom: bool,
    ) -> Result<(), String> {
        let target = if bottom {
            &mut self.bottom_foam_clearances
        } else {
            &mut self.plate_foam_clearances
        };
        add_foam_clearance(
            target,
            part,
            polygon,
            self.config.clearance,
            self.document.revision,
            &mut self.expanded_foam_cache,
        )
    }

    fn transform_opening(
        &self,
        part: &Part,
        opening: &CaseOpening,
        flip_back_z: bool,
    ) -> Option<CaseOpening> {
        let z = if flip_back_z && part.side == Side::Back {
            -self.config.pcb_thickness - opening.z - opening.height
        } else {
            opening.z
        };
        if !opening.z.is_finite()
            || !z.is_finite()
            || !opening.height.is_finite()
            || opening.height <= 0.0
        {
            return None;
        }
        Some(CaseOpening {
            z,
            height: opening.height,
            points: transform_part_points(part, &opening.points),
        })
    }

    fn collect_part_clearance_and_foam(
        &mut self,
        part: &Part,
        definition: Option<&PartDefinition>,
        mount: Option<
            &Result<super::part_mount::ResolvedPartMount, super::part_mount::MountResolveError>,
        >,
        profile: Option<&MechanicalPartProfile>,
        keepouts: &mut super::keepouts::KeepoutMap,
        reporter: &mut PartReporter<'_>,
    ) {
        if let Some(definition) = definition {
            match mount {
                Some(Ok(resolved)) => {
                    let volume = if profile
                        .and_then(|profile| profile.clearance_volumes.as_ref())
                        .is_some_and(|volumes| !volumes.is_empty())
                    {
                        None
                    } else {
                        clearance::synthesized_component_volume(
                            part,
                            definition,
                            self.config.pcb_thickness,
                            resolved.board_offset_mm(),
                        )
                    };
                    super::keepouts::add_part(
                        keepouts,
                        self.config,
                        part,
                        definition,
                        volume.is_some(),
                    );
                    if let Some(volume) = volume {
                        let effective_profile = profile.or(definition.mechanical_profile.as_ref());
                        let purpose =
                            classify_component_body_purpose(part, definition, effective_profile);
                        self.component_volumes.push((part.id.clone(), volume));
                        self.component_volume_purposes.push(purpose);
                    }
                    // Wave 1A: separate per-group socket occupancy (housings,
                    // pins, carriers, tails) keeps the under-MCU corridor
                    // free.
                    for occupancy in super::part_mount::occupancy_volumes(resolved) {
                        self.component_volumes
                            .push((part.id.clone(), occupancy.opening));
                        self.component_volume_purposes.push(occupancy.purpose);
                    }
                }
                Some(Err(error)) => {
                    // Invalid mounts fail before geometry; typed failures keep
                    // `socket-layout` vs `part-stack` reporting exact.
                    if error.is_socket_layout() {
                        reporter.report("socket-layout", Severity::Error, error.message());
                    } else {
                        reporter.report("part-stack", Severity::Error, error.message());
                    }
                    super::keepouts::add_part(keepouts, self.config, part, definition, false);
                }
                None => {
                    // Unreachable: `collect_part` always resolves a mount for
                    // present definitions. Keep the outline keepout.
                    super::keepouts::add_part(keepouts, self.config, part, definition, false);
                }
            }
        } else if let Err(message) = clearance::part_z_offset_mm(
            self.document,
            &self.board.id,
            part,
            &self.definitions_by_id,
        ) {
            // Missing definitions resolve part-only for stack diagnostics.
            reporter.report("part-stack", Severity::Error, &message);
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
                    match self.record_foam_clearance(part, &polygon, part.side == Side::Back) {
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
        stack_shift: f64,
        reporter: &mut PartReporter<'_>,
    ) {
        let surface_frame = definition.is_some_and(|d| {
            d.hardware_profile
                .as_ref()
                .is_some_and(|p| p.footprint_surface_volumes)
        });
        for volume in profile.clearance_volumes.iter().flatten() {
            let Some(mut transformed) = self
                .transform_opening(part, volume, surface_frame)
                .filter(|t| crate::geometry2d::is_finite_polygon(&t.points))
            else {
                reporter.report(
                    "clearance-volume",
                    Severity::Error,
                    "Clearance volumes need finite polygons/Z and positive height.",
                );
                continue;
            };
            transformed.z += stack_shift;
            let volume_bottom = transformed.z;
            let volume_top = transformed.z + transformed.height;
            let plate_foam_top = self.config.plate_foam_thickness;
            if self.config.plate_foam_thickness > 0.0
                && volume_bottom < plate_foam_top
                && volume_top > 0.0
                && let Err(message) = self.record_foam_clearance(part, &volume.points, false)
            {
                reporter.report("clearance-volume", Severity::Error, &message);
            }
            if self.config.bottom_foam_thickness > 0.0
                && volume_bottom < self.datums.pcb_bottom
                && volume_top > self.datums.bottom_foam_z
                && let Err(message) = self.record_foam_clearance(part, &volume.points, true)
            {
                reporter.report("clearance-volume", Severity::Error, &message);
            }
            let purpose = match definition {
                Some(definition) => {
                    classify_component_body_purpose(part, definition, Some(profile))
                }
                None => profile
                    .underside_purpose
                    .unwrap_or(ObstaclePurpose::Unknown(
                        UnknownObstacleReason::AmbiguousPurpose,
                    )),
            };
            self.component_volumes.push((part.id.clone(), transformed));
            self.component_volume_purposes.push(purpose);
        }
    }

    fn collect_profile_openings_and_clearances(
        &mut self,
        part: &Part,
        profile: &MechanicalPartProfile,
        reporter: &mut PartReporter<'_>,
    ) {
        for (opening_index, opening) in profile.openings.iter().flatten().enumerate() {
            let Some(transformed) = self
                .transform_opening(part, opening, true)
                .filter(|t| crate::case::valid_opening_polygon(&t.points))
            else {
                reporter.report(
                    &format!("profile-opening:{opening_index}"),
                    Severity::Error,
                    "Profile openings need simple in-range polygons, finite Z and positive height.",
                );
                continue;
            };
            self.profile_openings.push(transformed);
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
            if let Err(message) = self.record_foam_clearance(part, polygon, part.side == Side::Back)
            {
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
    board: &Board,
    part: &Part,
    definition: Option<&PartDefinition>,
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
        let linked = definition.is_some_and(|definition| {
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
    collect_part_geometry_inner(
        document,
        config,
        board,
        contours,
        keepouts,
        Some(&mut resolver.result.plate_contours),
        &mut resolver.result.diagnostics,
        &mut resolver.result.generation_blocked,
    )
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
            format!(
                "Foam clearances use inferred courtyard bounds for {inferred_count} {parts}. To customize, assign a mechanical profile or author a footprint courtyard."
            ),
            acc.inferred_foam_part_ids,
        );
    }
    if let Some(plate) = plate_contours {
        *plate = super::stack::union_plate_cutouts(
            diagnostics,
            generation_blocked,
            std::mem::take(&mut acc.plate_contours),
        );
    }
    PartGeometry {
        pcb_reference_contours: acc.pcb_reference_contours,
        component_volumes: acc.component_volumes,
        component_volume_purposes: acc.component_volume_purposes,
        profile_openings: acc.profile_openings,
        plate_foam_clearances: acc.plate_foam_clearances,
        bottom_foam_clearances: acc.bottom_foam_clearances,
    }
}

pub use super::battery::{
    BatterySpace, battery_edge_exits, battery_envelope, battery_keepout, battery_local_frame,
    effective_battery_envelope, effective_battery_keepout, mount_hits_battery_access,
    mount_hits_exact_ring, resized_battery_exit, resolve_battery_space, rotated_battery_exit,
    sloped_battery_envelope, sloped_plane_for_battery,
};
