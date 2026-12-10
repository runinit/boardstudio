use super::super::shared::*;
use super::constants::effective_carrier;
use super::state::InternalGasket;
use crate::geometry2d::{overlaps, point_segment_distance};
use crate::mechanical::dfm;
use crate::model::*;

pub(super) fn remaining_wall(pocket: &[Vec2], outer: &[Contour]) -> f64 {
    let mut minimum = f64::INFINITY;
    for (a, b) in pocket
        .iter()
        .zip(pocket.iter().cycle().skip(1))
        .take(pocket.len())
    {
        for contour in outer {
            for (c, d) in contour
                .points
                .iter()
                .zip(contour.points.iter().cycle().skip(1))
                .take(contour.points.len())
            {
                minimum = minimum
                    .min(point_segment_distance(*a, *c, *d))
                    .min(point_segment_distance(*c, *a, *b));
            }
        }
    }
    minimum
}

pub(super) fn retainer_installation(
    config: &MechanicalConfiguration,
) -> Option<InsertInstallation> {
    match part_method(config, "top-case") {
        PlateMethod::Printed
            if dfm::process_profile(config, "top-case")
                == Some(ManufacturingProcessProfile::Jlc3dpSla) =>
        {
            Some(InsertInstallation::Tapped)
        }
        PlateMethod::Printed => Some(InsertInstallation::HeatSet),
        PlateMethod::Cnc => Some(InsertInstallation::Tapped),
        _ => None,
    }
}

fn validate_gasket_spec(spec: GasketSpec<'_>) -> Result<(), String> {
    if spec.plate_mode == PlateMode::Plateless
        && spec.carrier == GasketCarrier::Plate
        && spec.style != GasketStyle::ORing
    {
        return Err(
            "Plateless gasket builds suspend the PCB itself: choose GasketCarrier::Pcb (or the O-ring style) instead of plate tabs.".into(),
        );
    }
    if effective_carrier(spec) == GasketCarrier::Pcb
        && matches!(spec.style, GasketStyle::Tadpole | GasketStyle::LeafSpring)
    {
        return Err(format!(
            "The {:?} gasket style cuts its retention into the switch plate and needs GasketCarrier::Plate; PCB-carried gaskets use PoronStrip, GasketSock, or ORing.",
            spec.style
        ));
    }
    if let Some(compression) = spec.compression {
        let finite_positive = [
            compression.free_thickness_mm,
            compression.max_compression_ratio,
        ];
        if finite_positive.iter().any(|v| !v.is_finite() || *v <= 0.)
            || compression.max_compression_ratio >= 1.
            || !compression.preload_ratio.is_finite()
            || !(0. ..0.5).contains(&compression.preload_ratio)
            || [
                compression.downward_travel_mm,
                compression.upward_travel_mm,
                compression.tolerance_mm,
                compression.lateral_clearance_mm,
                compression.hard_stop_clearance_mm,
            ]
            .iter()
            .any(|v| !v.is_finite() || *v < 0.)
        {
            return Err(
                "Gasket compression needs a positive free thickness, a preload ratio in [0, 0.5), a max compression ratio in (0, 1), and finite nonnegative travel, tolerance, and clearances.".into(),
            );
        }
        if compression.max_compression_ratio <= compression.preload_ratio {
            return Err(
                "Gasket max_compression_ratio must exceed preload_ratio or the pads bottom out before reaching travel.".into(),
            );
        }
    }
    match spec.closure {
        Some(CaseClosureSpec::Magnets {
            diameter_mm,
            depth_mm,
            step_height_mm,
            radial_clearance_mm,
            ..
        }) => {
            if ![diameter_mm, depth_mm, step_height_mm]
                .iter()
                .all(|v| v.is_finite() && **v > 0.)
                || !radial_clearance_mm.is_finite()
                || *radial_clearance_mm < 0.
            {
                return Err(
                    "Magnetic closure needs positive finite magnet diameter, pocket depth, and step height plus a nonnegative radial clearance.".into(),
                );
            }
        }
        Some(CaseClosureSpec::MagneticRails {
            strip_width_mm,
            strip_depth_mm,
            recess_clearance_mm,
            min_wall_mm,
            min_segment_length_mm,
            step_height_mm,
            radial_clearance_mm,
            profile,
        }) => {
            if ![
                strip_width_mm,
                strip_depth_mm,
                min_wall_mm,
                min_segment_length_mm,
                step_height_mm,
            ]
            .iter()
            .all(|v| v.is_finite() && **v > 0.)
                || ![recess_clearance_mm, radial_clearance_mm]
                    .iter()
                    .all(|v| v.is_finite() && **v >= 0.)
            {
                return Err(
                    "Magnetic rail closure needs positive finite strip width, depth, minimum wall, minimum segment length, and step height plus nonnegative clearances.".into(),
                );
            }
            let channel_width = *strip_width_mm + 2.0 * *recess_clearance_mm;
            if *min_segment_length_mm + 1e-9 < channel_width {
                return Err(
                    "Magnetic rail minimum segment length must be at least the channel width."
                        .into(),
                );
            }
            if let MagneticRailProfile::DiscArray { spacing_mm } = profile {
                let min_pitch = min_magnetic_rail_disc_pitch_mm(
                    *strip_width_mm,
                    *recess_clearance_mm,
                    *min_wall_mm,
                );
                if !spacing_mm.is_finite() || *spacing_mm + 1e-9 < min_pitch {
                    return Err(format!(
                        "Disc-array magnetic rail pitch ({spacing_mm:.2} mm) must be at least {min_pitch:.2} mm (channel width + minimum wall)."
                    ));
                }
            }
        }
        Some(CaseClosureSpec::Screws { .. } | CaseClosureSpec::Snap { .. }) | None => {}
    }
    if let Some(two_piece) = spec.two_piece
        && (!two_piece.bezel_top_height.is_finite()
            || !two_piece.bezel_margin.is_finite()
            || two_piece.bezel_margin < 0.
            || two_piece.parting_seam_z.is_some_and(|z| !z.is_finite())
            || two_piece
                .blocker
                .as_ref()
                .is_some_and(|blocker| !blocker.gap_mm.is_finite() || blocker.gap_mm < 0.))
    {
        return Err(
            "The gasket two-piece spec needs a finite bezel top, a nonnegative bezel margin, a finite parting seam, and a nonnegative blocker gap.".into(),
        );
    }
    Ok(())
}

fn require_positive(value: f64, label: &str) -> Result<(), String> {
    if !value.is_finite() || value <= 0. {
        return Err(format!(
            "{label} must be finite and positive (got {value})."
        ));
    }
    Ok(())
}

fn require_nonnegative(value: f64, label: &str) -> Result<(), String> {
    if !value.is_finite() || value < 0. {
        return Err(format!(
            "{label} must be finite and nonnegative (got {value})."
        ));
    }
    Ok(())
}

pub(super) fn validate(
    config: &MechanicalConfiguration,
    settings: &InternalGasketConfiguration,
    foam: &MechanicalGasketLayout,
    spec: GasketSpec<'_>,
    travel: f64,
) -> Result<(), String> {
    let hardware = &settings.hardware;
    require_positive(settings.minimum_wall, "Internal gasket minimum_wall")?;
    require_positive(foam.length, "Gasket layout length")?;
    require_positive(foam.width, "Gasket layout width")?;
    require_positive(foam.thickness, "Gasket layout thickness")?;
    require_positive(hardware.head_diameter, "Closure hardware head_diameter")?;
    require_positive(hardware.head_height, "Closure hardware head_height")?;
    require_positive(hardware.hole_diameter, "Closure hardware hole_diameter")?;
    require_positive(hardware.insert_diameter, "Closure hardware insert_diameter")?;
    require_positive(hardware.seat_diameter, "Closure hardware seat_diameter")?;
    require_positive(hardware.seat_depth, "Closure hardware seat_depth")?;
    require_positive(hardware.engagement, "Closure hardware engagement")?;
    require_positive(
        hardware.bottoming_clearance,
        "Closure hardware bottoming_clearance",
    )?;
    require_positive(hardware.roof, "Closure hardware roof")?;
    require_positive(hardware.surround, "Closure hardware surround")?;
    require_positive(hardware.thread_diameter, "Closure hardware thread_diameter")?;
    require_positive(hardware.pitch, "Closure hardware pitch")?;
    require_positive(hardware.insert_length, "Closure hardware insert_length")?;
    require_positive(hardware.seat_lead_depth, "Closure hardware seat_lead_depth")?;
    require_positive(
        hardware.seat_lead_diameter,
        "Closure hardware seat_lead_diameter",
    )?;
    require_positive(
        hardware.bearing_thickness,
        "Closure hardware bearing_thickness",
    )?;
    require_nonnegative(
        settings.support_clearance.unwrap_or(config.clearance),
        "Gasket support clearance",
    )?;
    require_nonnegative(settings.tolerance, "Internal gasket tolerance")?;
    require_nonnegative(hardware.thread_start, "Closure hardware thread_start")?;
    require_nonnegative(hardware.tip_allowance, "Closure hardware tip_allowance")?;
    if !(2..=64).contains(&settings.support_count) {
        return Err(format!(
            "Internal gasket support_count ({}) must be within 2..=64.",
            settings.support_count
        ));
    }
    if !foam.compression.is_finite() || !(0.0..0.5).contains(&foam.compression) {
        return Err(format!(
            "Gasket layout compression ({}) must be within [0, 0.5).",
            foam.compression
        ));
    }
    if hardware.screw_lengths.is_empty() {
        return Err("Closure hardware screw_lengths must list at least one screw length.".into());
    }
    if let Some(bad) = hardware
        .screw_lengths
        .iter()
        .find(|v| !v.is_finite() || **v <= 0.)
    {
        return Err(format!(
            "Closure hardware screw_lengths ({bad}) must be finite and positive."
        ));
    }
    if hardware.id.is_empty() {
        return Err("Closure hardware id must not be empty.".into());
    }
    if hardware.thread.is_empty() {
        return Err("Closure hardware thread designation must not be empty.".into());
    }
    if hardware.hole_diameter <= hardware.thread_diameter {
        return Err(format!(
            "Closure hole_diameter ({:.2} mm) must exceed thread_diameter ({:.2} mm) so the screw shank clears the lid.",
            hardware.hole_diameter, hardware.thread_diameter
        ));
    }
    if hardware.installation == InsertInstallation::Tapped
        && hardware.pitch >= hardware.thread_diameter
    {
        return Err(format!(
            "Tapped closure pitch ({:.2} mm) must be smaller than thread_diameter ({:.2} mm).",
            hardware.pitch, hardware.thread_diameter
        ));
    }
    if hardware.thread_start + hardware.engagement > hardware.insert_length {
        return Err(format!(
            "Closure thread_start ({:.2} mm) + engagement ({:.2} mm) exceeds insert_length ({:.2} mm).",
            hardware.thread_start, hardware.engagement, hardware.insert_length
        ));
    }
    if hardware.seat_depth < hardware.insert_length + hardware.bottoming_clearance {
        return Err(format!(
            "Closure seat_depth ({:.2} mm) must be at least insert_length ({:.2} mm) + bottoming_clearance ({:.2} mm).",
            hardware.seat_depth, hardware.insert_length, hardware.bottoming_clearance
        ));
    }
    if hardware.seat_lead_depth >= hardware.seat_depth {
        return Err(format!(
            "Closure seat_lead_depth ({:.2} mm) must be smaller than seat_depth ({:.2} mm).",
            hardware.seat_lead_depth, hardware.seat_depth
        ));
    }
    if hardware.seat_lead_diameter <= hardware.seat_diameter {
        return Err(format!(
            "Closure seat_lead_diameter ({:.2} mm) must exceed seat_diameter ({:.2} mm) so the lead-in guides the insert.",
            hardware.seat_lead_diameter, hardware.seat_diameter
        ));
    }
    if hardware.seat_lead_diameter > hardware.insert_diameter {
        return Err(format!(
            "Closure seat_lead_diameter ({:.2} mm) must not exceed insert_diameter ({:.2} mm).",
            hardware.seat_lead_diameter, hardware.insert_diameter
        ));
    }
    if let Some(fixed) = hardware.fixed_length {
        if !fixed.is_finite() || fixed <= 0. {
            return Err(format!(
                "Closure fixed_length ({fixed}) must be finite and positive."
            ));
        }
        if !hardware.screw_lengths.contains(&fixed) {
            return Err(format!(
                "Closure fixed_length ({fixed:.1} mm) is not in screw_lengths ({:?}); choose a listed length or automatic length.",
                hardware.screw_lengths
            ));
        }
    }
    if !matches!(
        part_method(config, "bottom"),
        PlateMethod::Printed | PlateMethod::Cnc
    ) || retainer_installation(config).as_ref() != Some(&hardware.installation)
    {
        return Err("Selected insert installation is incompatible with the top-case process; supply a matching printed or machined installation specification.".into());
    }
    if config.wall_thickness < settings.minimum_wall {
        return Err("Nominal wall is smaller than the minimum wall behind gasket pockets.".into());
    }
    if hardware.head_diameter <= hardware.hole_diameter {
        return Err(format!(
            "Closure head_diameter ({:.2} mm) must exceed hole_diameter ({:.2} mm) so the screw head bears on the lid.",
            hardware.head_diameter, hardware.hole_diameter
        ));
    }
    if hardware.seat_diameter >= hardware.insert_diameter {
        return Err(format!(
            "Closure seat_diameter ({:.2} mm) must be smaller than insert_diameter ({:.2} mm) so the seat grips the insert.",
            hardware.seat_diameter, hardware.insert_diameter
        ));
    }
    if hardware.engagement + hardware.bottoming_clearance > hardware.seat_depth {
        return Err(format!(
            "Closure engagement ({:.2} mm) + bottoming_clearance ({:.2} mm) exceeds seat_depth ({:.2} mm).",
            hardware.engagement, hardware.bottoming_clearance, hardware.seat_depth
        ));
    }
    validate_gasket_spec(spec)?;
    if !travel.is_finite() || travel <= 0. {
        return Err("Gasket travel must be positive and finite.".into());
    }
    // Rebound extends the far pad by the upward travel; without a compression
    // spec both directions share the single travel value (legacy behavior).
    let travel_up = spec
        .compression
        .map(|compression| compression.upward_travel_mm)
        .unwrap_or(travel);
    if foam
        .adhesive_thickness
        .is_some_and(|v| !v.is_finite() || v < 0.)
        || foam.minimum_foam_thickness.is_some_and(|v| {
            !v.is_finite()
                || v < 0.
                || v > foam.thickness
                || foam.thickness * (1. - foam.compression) - travel - settings.tolerance < v
        })
    {
        return Err("Adhesive thickness or the minimum compressed foam thickness is incompatible with the requested travel.".into());
    }
    // Contact is lost only past the preload deflection: at exactly the
    // boundary the rebounding pad rests at free length, still touching.
    if travel.max(travel_up) + settings.tolerance > foam.thickness * foam.compression {
        return Err("Upper or lower pad loses contact before the requested vertical travel; reduce travel or choose a different preload.".into());
    }
    if travel + settings.tolerance >= foam.thickness * (1. - foam.compression) {
        return Err(
            "The compressing gasket has no remaining thickness at the vertical travel limit."
                .into(),
        );
    }
    Ok(())
}

impl InternalGasket<'_> {
    pub(super) fn validate_layout(
        &self,
        chosen: &[(String, Candidate, f64, f64)],
        result: &mut MechanicalAssembly,
    ) {
        // PCB-carried layouts guide rather than block: synthesis guarantees
        // tabs exist, so sparse or single-sided user tab sets warn instead of
        // failing the build.
        if self.carrier == GasketCarrier::Pcb {
            for (index, ring) in self.rings.iter().enumerate() {
                let id = region_id(self.document, &self.config.board_id, ring, index);
                let normals: Vec<Vec2> = result
                    .gasket_supports
                    .iter()
                    .filter(|support| support.region_id == id)
                    .map(|support| support.normal)
                    .collect();
                if normals.len() < 2 {
                    result.diagnostics.push(case_finding(
                        format!("gasket-tab-coverage:{id}"),
                        Severity::Warning,
                        "A floating PCB gasket region floats best on at least two tabs; add another BoardStudio:GasketTab or reset to the canonical placements.",
                        vec![],
                    ));
                    continue;
                }
                let opposed = normals.iter().enumerate().any(|(a, first)| {
                    normals
                        .iter()
                        .skip(a + 1)
                        .any(|second| first.x * second.x + first.y * second.y < -0.5)
                });
                if !opposed {
                    result.diagnostics.push(case_finding(
                        format!("gasket-tab-coverage:{id}"),
                        Severity::Warning,
                        "Gasket tabs should oppose across the PCB; single-sided tabs let the board rock under typing load.",
                        vec![],
                    ));
                }
            }
            record_support_fit_errors(result);
            self.validate_magnetic_rail_layout(result);
            return;
        }
        // Validate final reflected positions together, not against a follower's temporary placement.
        for (index, (id, candidate, length, width)) in chosen.iter().enumerate() {
            let pocket = self.pocket(candidate, *length, *width);
            if chosen[..index]
                .iter()
                .any(|(_, other, other_length, other_width)| {
                    overlaps(&pocket, &self.pocket(other, *other_length, *other_width))
                })
                && let Some(support) = result.gasket_supports.iter_mut().find(|s| s.id == *id)
            {
                support.fit_error =
                    Some("Gasket overlaps another support; shorten or move it.".into());
            }
        }
        for (index, ring) in self.rings.iter().enumerate() {
            let id = region_id(self.document, &self.config.board_id, ring, index);
            let normals: Vec<Vec2> = result
                .gasket_supports
                .iter()
                .filter(|support| support.region_id == id)
                .map(|support| support.normal)
                .collect();
            if !has_balanced_perimeter_coverage(&normals) {
                result.diagnostics.push(case_finding(
                    format!("gasket-coverage:{id}"),
                    Severity::Error,
                    "Gaskets must support opposing or at least three perimeter sides; move or reset the supports to restore coverage.",
                    vec![],
                ));
                result.generation_blocked = true;
            }
        }
        record_support_fit_errors(result);
        self.validate_magnetic_rail_layout(result);
    }

    pub(super) fn emit_closure_warnings(&self, result: &mut MechanicalAssembly) {
        match self.closure {
            Some(CaseClosureSpec::Screws {
                hardware_id: Some(requested),
            }) => result.diagnostics.push(case_finding(
                "closure-hardware",
                Severity::Warning,
                format!(
                    "Closure hardware '{requested}' is not resolved to a gasket screw preset; the internal M2 gasket closure hardware was built instead."
                ),
                vec!["bottom".into(), "top-case".into()],
            )),
            Some(CaseClosureSpec::Snap { .. }) => result.diagnostics.push(case_finding(
                "closure-snap",
                Severity::Warning,
                "Snap-fit closure is not modeled for gasket mounts; an outboard screw closure was built instead.",
                vec!["bottom".into(), "top-case".into()],
            )),
            _ => {}
        }
    }

    /// Plateless retention validation: plate-mount stabilizers and 3-pin
    /// switches (flagged through a numeric `pins` part property) have nothing
    /// to hold them without a switch plate.
    pub(super) fn emit_plateless_warnings(&self, result: &mut MechanicalAssembly) {
        let stabilizers: Vec<String> = self
            .config
            .stabilizers
            .iter()
            .flatten()
            .filter(|stabilizer| stabilizer.kind == MechanicalStabilizerKind::PlateMount)
            .map(|stabilizer| stabilizer.part_id.clone())
            .collect();
        if !stabilizers.is_empty() {
            result.diagnostics.push(case_finding(
                "plateless-stabilizers",
                Severity::Warning,
                "Plateless builds need PCB-mount stabilizers; these wide keys still request plate-mount stabilizers.",
                stabilizers,
            ));
        }
        let board_members: std::collections::BTreeSet<_> = self
            .document
            .boards
            .iter()
            .find(|board| board.id == self.config.board_id)
            .map(|board| board.part_ids.iter().collect())
            .unwrap_or_default();
        let three_pin: Vec<String> = self
            .document
            .parts
            .iter()
            .filter(|part| board_members.contains(&part.id))
            .filter(|part| {
                self.document.definitions.iter().any(|definition| {
                    definition.id == part.definition_id && definition.kind == PartKind::Switch
                })
            })
            .filter(|part| {
                part.properties.as_ref().is_some_and(|properties| {
                    properties.get("pins").is_some_and(|pins| {
                        pins.as_u64() == Some(3)
                            || pins.as_i64() == Some(3)
                            || pins.as_f64() == Some(3.)
                    })
                })
            })
            .map(|part| part.id.clone())
            .collect();
        if !three_pin.is_empty() {
            result.diagnostics.push(case_finding(
                "plateless-switch-retention",
                Severity::Warning,
                "Plateless builds need 5-pin PCB-mount switches for retention; these switches are flagged as 3-pin plate-mount.",
                three_pin,
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanical::profiles::{default_gasket_layout, default_internal_gasket};
    use crate::test_support::configuration;

    struct Setup {
        config: MechanicalConfiguration,
        settings: InternalGasketConfiguration,
        foam: MechanicalGasketLayout,
    }

    fn setup() -> Setup {
        Setup {
            config: configuration("board"),
            settings: default_internal_gasket(),
            foam: default_gasket_layout(),
        }
    }

    fn spec() -> GasketSpec<'static> {
        GasketSpec {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: None,
            closure: None,
            two_piece: None,
        }
    }

    fn check(setup: &Setup) -> Result<(), String> {
        validate(&setup.config, &setup.settings, &setup.foam, spec(), 0.1)
    }

    #[test]
    fn valid_defaults_pass() {
        check(&setup()).unwrap();
    }

    type ValidationCase = (&'static str, fn(&mut Setup), &'static str);

    #[test]
    fn each_dimension_and_relation_reports_its_own_field() {
        let cases: Vec<ValidationCase> = vec![
            (
                "minimum_wall",
                |s| s.settings.minimum_wall = 0.0,
                "minimum_wall",
            ),
            ("length", |s| s.foam.length = -1.0, "Gasket layout length"),
            ("width", |s| s.foam.width = 0.0, "Gasket layout width"),
            (
                "thickness",
                |s| s.foam.thickness = f64::NAN,
                "Gasket layout thickness",
            ),
            (
                "head_diameter",
                |s| s.settings.hardware.head_diameter = 0.0,
                "head_diameter",
            ),
            (
                "head_height",
                |s| s.settings.hardware.head_height = -2.0,
                "head_height",
            ),
            (
                "hole_diameter",
                |s| s.settings.hardware.hole_diameter = 0.0,
                "hole_diameter",
            ),
            (
                "insert_diameter",
                |s| s.settings.hardware.insert_diameter = 0.0,
                "insert_diameter",
            ),
            (
                "seat_diameter",
                |s| s.settings.hardware.seat_diameter = -1.0,
                "seat_diameter",
            ),
            (
                "seat_depth",
                |s| s.settings.hardware.seat_depth = 0.0,
                "seat_depth",
            ),
            (
                "engagement",
                |s| s.settings.hardware.engagement = 0.0,
                "engagement",
            ),
            (
                "bottoming_clearance",
                |s| s.settings.hardware.bottoming_clearance = 0.0,
                "bottoming_clearance",
            ),
            ("roof", |s| s.settings.hardware.roof = 0.0, "roof"),
            (
                "surround",
                |s| s.settings.hardware.surround = f64::INFINITY,
                "surround",
            ),
            (
                "thread_diameter",
                |s| s.settings.hardware.thread_diameter = 0.0,
                "thread_diameter",
            ),
            ("pitch", |s| s.settings.hardware.pitch = 0.0, "pitch"),
            (
                "insert_length",
                |s| s.settings.hardware.insert_length = -3.0,
                "insert_length",
            ),
            (
                "seat_lead_depth",
                |s| s.settings.hardware.seat_lead_depth = 0.0,
                "seat_lead_depth",
            ),
            (
                "seat_lead_diameter",
                |s| s.settings.hardware.seat_lead_diameter = 0.0,
                "seat_lead_diameter",
            ),
            (
                "bearing_thickness",
                |s| s.settings.hardware.bearing_thickness = 0.0,
                "bearing_thickness",
            ),
            (
                "support_clearance",
                |s| s.settings.support_clearance = Some(-0.5),
                "support clearance",
            ),
            ("tolerance", |s| s.settings.tolerance = -0.1, "tolerance"),
            (
                "thread_start",
                |s| s.settings.hardware.thread_start = -1.0,
                "thread_start",
            ),
            (
                "tip_allowance",
                |s| s.settings.hardware.tip_allowance = f64::NAN,
                "tip_allowance",
            ),
            (
                "support_count_low",
                |s| s.settings.support_count = 1,
                "support_count",
            ),
            (
                "support_count_high",
                |s| s.settings.support_count = 65,
                "support_count",
            ),
            (
                "compression_range",
                |s| s.foam.compression = 0.5,
                "compression",
            ),
            (
                "compression_nan",
                |s| s.foam.compression = f64::NAN,
                "compression",
            ),
            (
                "screw_lengths_empty",
                |s| s.settings.hardware.screw_lengths.clear(),
                "screw_lengths",
            ),
            (
                "screw_lengths_value",
                |s| s.settings.hardware.screw_lengths = vec![8.0, 0.0],
                "screw_lengths",
            ),
            ("id", |s| s.settings.hardware.id.clear(), "hardware id"),
            (
                "thread",
                |s| s.settings.hardware.thread.clear(),
                "thread designation",
            ),
            (
                "hole_vs_thread",
                |s| s.settings.hardware.hole_diameter = 2.0,
                "hole_diameter",
            ),
            (
                "tapped_pitch",
                |s| {
                    s.settings.hardware.installation = InsertInstallation::Tapped;
                    s.settings.hardware.pitch = 2.0;
                },
                "pitch",
            ),
            (
                "thread_start_plus_engagement",
                |s| s.settings.hardware.thread_start = 1.0,
                "thread_start",
            ),
            (
                "seat_depth_short",
                |s| s.settings.hardware.seat_depth = 3.4,
                "seat_depth",
            ),
            (
                "lead_depth",
                |s| s.settings.hardware.seat_lead_depth = 3.5,
                "seat_lead_depth",
            ),
            (
                "lead_diameter_small",
                |s| s.settings.hardware.seat_lead_diameter = 2.8,
                "seat_lead_diameter",
            ),
            (
                "lead_diameter_large",
                |s| s.settings.hardware.seat_lead_diameter = 3.3,
                "seat_lead_diameter",
            ),
            (
                "fixed_length_unlisted",
                |s| s.settings.hardware.fixed_length = Some(9.0),
                "fixed_length",
            ),
            (
                "fixed_length_nonpositive",
                |s| s.settings.hardware.fixed_length = Some(0.0),
                "fixed_length",
            ),
            (
                "head_vs_hole",
                |s| s.settings.hardware.head_diameter = 2.2,
                "head_diameter",
            ),
        ];
        for (name, mutate, field) in cases {
            let mut setup = setup();
            mutate(&mut setup);
            match check(&setup) {
                Err(message) => assert!(
                    message.contains(field),
                    "{name}: error {message:?} names {field}"
                ),
                Ok(()) => panic!("{name}: expected {field} error, got Ok"),
            }
        }
    }
}
