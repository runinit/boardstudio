use super::super::shared::*;
use super::constants::effective_carrier;
use super::state::InternalGasket;
use crate::compilers::shared::CompiledEnclosure;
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
    // Field-level closure, compression, tuning, pad, and two-piece rules live with
    // the model so the editor and the compiler reject exactly the same specs.
    spec.closure.validate()?;
    spec.compression.validate()?;
    spec.tuning.validate()?;
    spec.pad.validate()?;
    if let Some(two_piece) = spec.two_piece {
        two_piece.validate()?;
    }
    Ok(())
}

pub(super) fn validate(
    config: &MechanicalConfiguration,
    settings: &GasketSettings,
    foam: &GasketFoam,
    spec: GasketSpec<'_>,
    travel: f64,
) -> Result<(), String> {
    let hardware = &settings.hardware;
    // Process-independent hardware geometry rules are owned by the model.
    hardware.validate()?;
    require_finite_nonnegative(
        settings.support_clearance.unwrap_or(config.clearance),
        "Gasket support clearance",
    )?;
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
    validate_gasket_spec(spec)?;
    if !travel.is_finite() || travel <= 0. {
        return Err("Gasket travel must be positive and finite.".into());
    }
    // Rebound extends the far pad by the upward travel.
    let travel_up = spec.compression.upward_travel_mm;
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
        out: &mut CompiledEnclosure,
    ) {
        // PCB-carried layouts guide rather than block: synthesis guarantees
        // tabs exist, so sparse or single-sided user tab sets warn instead of
        // failing the build.
        if self.carrier == GasketCarrier::Pcb {
            for (index, ring) in self.rings.iter().enumerate() {
                let id = region_id(self.document, &self.config.board_id, ring, index);
                let normals: Vec<Vec2> = out
                    .gasket_outputs
                    .as_ref()
                    .map_or(&[][..], |g| g.supports.as_slice())
                    .iter()
                    .filter(|support| support.region_id == id)
                    .map(|support| support.normal)
                    .collect();
                if normals.len() < 2 {
                    out.diagnostics.push(case_finding(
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
                    out.diagnostics.push(case_finding(
                        format!("gasket-tab-coverage:{id}"),
                        Severity::Warning,
                        "Gasket tabs should oppose across the PCB; single-sided tabs let the board rock under typing load.",
                        vec![],
                    ));
                }
            }
            record_support_fit_errors(out);
            self.validate_magnetic_rail_layout(out);
            return;
        }
        // Validate final reflected positions together, not against a follower's temporary placement.
        {
            let supports = &mut out
                .gasket_outputs
                .get_or_insert_with(Default::default)
                .supports;
            for (index, (id, candidate, length, width)) in chosen.iter().enumerate() {
                let pocket = self.pocket(candidate, *length, *width);
                if chosen[..index]
                    .iter()
                    .any(|(_, other, other_length, other_width)| {
                        overlaps(&pocket, &self.pocket(other, *other_length, *other_width))
                    })
                    && let Some(support) = supports.iter_mut().find(|s| s.id == *id)
                {
                    support.fit_error =
                        Some("Gasket overlaps another support; shorten or move it.".into());
                }
            }
        }
        for (index, ring) in self.rings.iter().enumerate() {
            let id = region_id(self.document, &self.config.board_id, ring, index);
            let normals: Vec<Vec2> = out
                .gasket_outputs
                .as_ref()
                .map_or(&[][..], |g| g.supports.as_slice())
                .iter()
                .filter(|support| support.region_id == id)
                .map(|support| support.normal)
                .collect();
            if !has_balanced_perimeter_coverage(&normals) {
                out.diagnostics.push(case_finding(
                    format!("gasket-coverage:{id}"),
                    Severity::Error,
                    "Gaskets must support opposing or at least three perimeter sides; move or reset the supports to restore coverage.",
                    vec![],
                ));
                out.generation_blocked = true;
            }
        }
        record_support_fit_errors(out);
        self.validate_magnetic_rail_layout(out);
    }

    pub(super) fn emit_closure_warnings(&self, out: &mut CompiledEnclosure) {
        match self.closure {
            CaseClosureSpec::Screws {
                hardware_id: Some(requested),
                ..
            } => out.diagnostics.push(case_finding(
                "closure-hardware",
                Severity::Warning,
                format!(
                    "Closure hardware '{requested}' is not resolved to a gasket screw preset; the internal M2 gasket closure hardware was built instead."
                ),
                vec!["bottom".into(), "top-case".into()],
            )),
            CaseClosureSpec::Snap { .. } => out.diagnostics.push(case_finding(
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
    pub(super) fn emit_plateless_warnings(&self, out: &mut CompiledEnclosure) {
        let stabilizers: Vec<String> = self
            .config
            .stabilizers
            .iter()
            .flatten()
            .filter(|stabilizer| stabilizer.kind == MechanicalStabilizerKind::PlateMount)
            .map(|stabilizer| stabilizer.part_id.clone())
            .collect();
        if !stabilizers.is_empty() {
            out.diagnostics.push(case_finding(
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
            out.diagnostics.push(case_finding(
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
    use crate::test_support::configuration;

    struct Setup {
        config: MechanicalConfiguration,
        architecture: EnclosureArchitecture,
    }

    impl Setup {
        fn compression(&mut self) -> &mut GasketCompressionSpec {
            match &mut self.architecture {
                EnclosureArchitecture::Gasket { compression, .. } => compression,
                _ => unreachable!("gasket fixture"),
            }
        }

        fn tuning(&mut self) -> &mut GasketTuningSpec {
            match &mut self.architecture {
                EnclosureArchitecture::Gasket { tuning, .. } => tuning,
                _ => unreachable!("gasket fixture"),
            }
        }

        fn pad(&mut self) -> &mut GasketPadSpec {
            match &mut self.architecture {
                EnclosureArchitecture::Gasket { pad, .. } => pad,
                _ => unreachable!("gasket fixture"),
            }
        }

        fn hardware(&mut self) -> &mut InternalClosureHardware {
            match &mut self.architecture {
                EnclosureArchitecture::Gasket {
                    closure: CaseClosureSpec::Screws { hardware, .. },
                    ..
                } => hardware,
                _ => unreachable!("screw-closed gasket fixture"),
            }
        }
    }

    fn setup() -> Setup {
        Setup {
            config: configuration("board"),
            architecture: EnclosureArchitecture::plate_tab_gasket_default(),
        }
    }

    fn check(setup: &Setup) -> Result<(), String> {
        let spec = GasketSpec::of(&setup.architecture).expect("gasket fixture");
        let settings = GasketSettings::resolve(spec);
        let foam = GasketFoam::resolve(spec, &[]);
        validate(&setup.config, &settings, &foam, spec, 0.1)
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
                |s| s.tuning().minimum_wall_mm = 0.0,
                "minimum_wall",
            ),
            ("length", |s| s.pad().length_mm = -1.0, "pad length_mm"),
            ("width", |s| s.pad().width_mm = 0.0, "pad width_mm"),
            (
                "thickness",
                |s| s.compression().free_thickness_mm = f64::NAN,
                "free_thickness_mm",
            ),
            (
                "head_diameter",
                |s| s.hardware().head_diameter = 0.0,
                "head_diameter",
            ),
            (
                "head_height",
                |s| s.hardware().head_height = -2.0,
                "head_height",
            ),
            (
                "hole_diameter",
                |s| s.hardware().hole_diameter = 0.0,
                "hole_diameter",
            ),
            (
                "insert_diameter",
                |s| s.hardware().insert_diameter = 0.0,
                "insert_diameter",
            ),
            (
                "seat_diameter",
                |s| s.hardware().seat_diameter = -1.0,
                "seat_diameter",
            ),
            (
                "seat_depth",
                |s| s.hardware().seat_depth = 0.0,
                "seat_depth",
            ),
            (
                "engagement",
                |s| s.hardware().engagement = 0.0,
                "engagement",
            ),
            (
                "bottoming_clearance",
                |s| s.hardware().bottoming_clearance = 0.0,
                "bottoming_clearance",
            ),
            ("roof", |s| s.hardware().roof = 0.0, "roof"),
            (
                "surround",
                |s| s.hardware().surround = f64::INFINITY,
                "surround",
            ),
            (
                "thread_diameter",
                |s| s.hardware().thread_diameter = 0.0,
                "thread_diameter",
            ),
            ("pitch", |s| s.hardware().pitch = 0.0, "pitch"),
            (
                "insert_length",
                |s| s.hardware().insert_length = -3.0,
                "insert_length",
            ),
            (
                "seat_lead_depth",
                |s| s.hardware().seat_lead_depth = 0.0,
                "seat_lead_depth",
            ),
            (
                "seat_lead_diameter",
                |s| s.hardware().seat_lead_diameter = 0.0,
                "seat_lead_diameter",
            ),
            (
                "bearing_thickness",
                |s| s.hardware().bearing_thickness = 0.0,
                "bearing_thickness",
            ),
            (
                "support_clearance",
                |s| s.tuning().support_clearance_mm = Some(-0.5),
                "support clearance",
            ),
            (
                "tolerance",
                |s| s.compression().tolerance_mm = -0.1,
                "tolerance",
            ),
            (
                "thread_start",
                |s| s.hardware().thread_start = -1.0,
                "thread_start",
            ),
            (
                "tip_allowance",
                |s| s.hardware().tip_allowance = f64::NAN,
                "tip_allowance",
            ),
            (
                "support_count_low",
                |s| s.tuning().support_count = 1,
                "support_count",
            ),
            (
                "support_count_high",
                |s| s.tuning().support_count = 65,
                "support_count",
            ),
            (
                "compression_range",
                |s| s.compression().preload_ratio = 0.5,
                "compression",
            ),
            (
                "compression_nan",
                |s| s.compression().preload_ratio = f64::NAN,
                "compression",
            ),
            (
                "screw_lengths_empty",
                |s| s.hardware().screw_lengths.clear(),
                "screw_lengths",
            ),
            (
                "screw_lengths_value",
                |s| s.hardware().screw_lengths = vec![8.0, 0.0],
                "screw_lengths",
            ),
            ("id", |s| s.hardware().id.clear(), "hardware id"),
            (
                "thread",
                |s| s.hardware().thread.clear(),
                "thread designation",
            ),
            (
                "thread_blank",
                |s| s.hardware().thread = "  ".into(),
                "thread designation",
            ),
            (
                "hole_vs_thread",
                |s| s.hardware().hole_diameter = 2.0,
                "hole_diameter",
            ),
            (
                "tapped_pitch",
                |s| {
                    s.hardware().installation = InsertInstallation::Tapped;
                    s.hardware().pitch = 2.0;
                },
                "pitch",
            ),
            (
                "thread_start_plus_engagement",
                |s| s.hardware().thread_start = 1.0,
                "thread_start",
            ),
            (
                "seat_depth_short",
                |s| s.hardware().seat_depth = 3.4,
                "seat_depth",
            ),
            (
                "lead_depth",
                |s| s.hardware().seat_lead_depth = 3.5,
                "seat_lead_depth",
            ),
            (
                "lead_diameter_small",
                |s| s.hardware().seat_lead_diameter = 2.8,
                "seat_lead_diameter",
            ),
            (
                "lead_diameter_large",
                |s| s.hardware().seat_lead_diameter = 3.3,
                "seat_lead_diameter",
            ),
            (
                "fixed_length_unlisted",
                |s| s.hardware().fixed_length = Some(9.0),
                "fixed_length",
            ),
            (
                "fixed_length_nonpositive",
                |s| s.hardware().fixed_length = Some(0.0),
                "fixed_length",
            ),
            (
                "head_vs_hole",
                |s| s.hardware().head_diameter = 2.2,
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

    #[test]
    fn compiler_and_model_agree_on_closure_and_compression_specs() {
        let travel = |downward_travel_mm| GasketCompressionSpec {
            downward_travel_mm,
            ..GasketCompressionSpec::poron_default()
        };
        let magnets = |step_height_mm| CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 2.1,
            step_height_mm,
            radial_clearance_mm: 0.15,
            min_per_half: 4,
        };
        let rails = |step: f64| {
            let mut rails = CaseClosureSpec::default_magnetic_rails();
            if let CaseClosureSpec::MagneticRails { step_height_mm, .. } = &mut rails {
                *step_height_mm = step;
            }
            rails
        };
        let below_step = MIN_CLOSURE_STEP_HEIGHT_MM - 0.01;
        let screws = CaseClosureSpec::default_screws;
        let poron = GasketCompressionSpec::poron_default;
        let cases = [
            (travel(0.25), screws(), true),
            (travel(0.0), screws(), false),
            (travel(MIN_GASKET_DOWNWARD_TRAVEL_MM), screws(), true),
            (poron(), magnets(3.0), true),
            (poron(), magnets(below_step), false),
            (poron(), rails(MIN_CLOSURE_STEP_HEIGHT_MM), true),
            (poron(), rails(below_step), false),
        ];
        for (compression, closure, valid) in cases {
            let architecture = EnclosureArchitecture::Gasket {
                style: GasketStyle::PoronStrip,
                carrier: GasketCarrier::Plate,
                plate_mode: PlateMode::Plated,
                compression: compression.clone(),
                closure: closure.clone(),
                tuning: GasketTuningSpec::default(),
                pad: GasketPadSpec::default(),
                two_piece: None,
            };
            let gasket = GasketSpec::of(&architecture).expect("gasket architecture");
            let model = architecture.validate();
            let compiler = validate_gasket_spec(gasket);
            assert_eq!(model, compiler, "{compression:?} {closure:?}");
            assert_eq!(
                model.is_ok(),
                valid,
                "{compression:?} {closure:?}: {model:?}"
            );
        }
    }
}
