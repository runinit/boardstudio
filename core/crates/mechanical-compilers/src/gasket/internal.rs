//! Versioned internal plate-tab construction. Legacy projects never enter this path.
use super::shared::*;
use crate::compilers::shared::CompiledEnclosure;
use crate::geometry2d::polygon_within_contours as contained;
use crate::mechanical::dfm;
use crate::mechanical::keepouts::KeepoutMap;
use crate::mechanical::types::expanded_outline;
use crate::model::*;
mod assembly;
mod closures;
mod constants;
mod envelope;
mod magnetic_rails;
pub mod motion;
mod overlap;
mod perimeter_fit;
mod placement;
mod planning;
mod state;
mod styles;
mod tabs;
mod validation;

use constants::effective_carrier;
/// Crate-visible re-exports of the private gasket constants so the shared
/// fallback live path (`gasket::shared`) can reuse the single source of truth
/// without widening `constants.rs` itself.
pub(crate) const TAB_MARGIN: f64 = constants::TAB_MARGIN;
pub(crate) const OFFSET_GRID_ALLOWANCE: f64 = constants::OFFSET_GRID_ALLOWANCE;
pub(crate) const MAGNET_POCKET_ALLOWANCE_MM: f64 = constants::MAGNET_POCKET_ALLOWANCE_MM;
pub(crate) const MAGNET_MIN_WALL_MM: f64 = constants::MAGNET_MIN_WALL_MM;
pub(crate) const SOCK_WALL_MM: f64 = constants::SOCK_WALL;
use envelope::{EnvelopeContext, resolve_internal_envelope};
use state::InternalGasket;
use tabs::{PcbTab, placed_pcb_tabs, synthesize_pcb_tabs};
use validation::validate;

pub struct GasketInputs<'a> {
    pub component_volumes: &'a [(String, CaseOpening)],
    pub keepouts: &'a KeepoutMap,
    pub accepted_contours: &'a [Contour],
    /// Shell openings (`bottom` body openings) captured before the shells are
    /// re-planned. Passed explicitly so `generate` no longer reads them back
    /// off the bottom body mid-build.
    pub shell_openings: &'a [CaseOpening],
    /// Whether datum solving already reserved gasket travel clearance above the
    /// battery (either because the cell recesses into the bottom or fits above
    /// the nominal floor with `gasket_clear` reserved in `battery_z`).
    pub battery_has_gasket_clearance: bool,
}

/// Matches screw-closure insert installation to the top-case process.
pub fn reconcile_installation(config: &mut MechanicalConfiguration) {
    if let Some(installation) =
        crate::mechanical::rules::body_insert_installation(config, "top-case")
        && let EnclosureArchitecture::Gasket {
            closure: CaseClosureSpec::Screws { hardware, .. },
            ..
        } = &mut config.architecture
    {
        hardware.installation = installation;
    }
}

struct PreparedInputs {
    foam: GasketFoam,
    settings: GasketSettings,
    travel: f64,
}

fn prepare_gasket_inputs(config: &MechanicalConfiguration, spec: GasketSpec<'_>) -> PreparedInputs {
    let foam = GasketFoam::resolve(spec, &config.gasket_supports);
    let mut settings = GasketSettings::resolve(spec);
    // Untouched curated hardware follows the top-case process installation.
    let mut default = InternalClosureHardware::default_m2();
    default.installation = settings.hardware.installation.clone();
    if settings.hardware == default
        && let Some(installation) =
            crate::mechanical::rules::body_insert_installation(config, "top-case")
    {
        settings.hardware.installation = installation;
    }
    PreparedInputs {
        foam,
        settings,
        travel: spec.compression.downward_travel_mm,
    }
}

fn build_planning_rings_and_tabs(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    carrier: GasketCarrier,
    rings: &[Contour],
    keepouts: &KeepoutMap,
    openings: &[CaseOpening],
    missing_tab_diag: Option<&mut CompiledEnclosure>,
) -> Result<(Vec<PcbTab>, Vec<Contour>), String> {
    if carrier != GasketCarrier::Pcb {
        return Ok((Vec::new(), rings.to_vec()));
    }
    let discovered = placed_pcb_tabs(document, config, rings)?;
    let tabs = if discovered.is_empty() {
        if let Some(out) = missing_tab_diag {
            out.diagnostics.push(case_finding(
                "mechanical:pcb-gasket-tabs-missing",
                Severity::Warning,
                "Floating-PCB gasket synthesized preview tabs because no BoardStudio:GasketTab footprints are placed on the PCB; generate or place gasket tabs before manufacturing so PCB and case stay synchronized.",
                vec![config.board_id.clone()],
            ));
        }
        synthesize_pcb_tabs(document, &config.board_id, rings, keepouts, openings)
    } else {
        discovered
    };
    // Union each ring with its own tabs separately so ring count and order
    // (and every tab's region index) survive planning.
    let mut planned = Vec::with_capacity(rings.len());
    for (index, ring) in rings.iter().enumerate() {
        let solids: Vec<Vec<Vec2>> = tabs
            .iter()
            .filter(|tab| tab.region == index)
            .map(|tab| tab.tab_outline.clone())
            .collect();
        planned.extend(
            union(std::slice::from_ref(ring), &solids)
                .into_iter()
                .filter(|contour| !contour.hole),
        );
    }
    Ok((tabs, planned))
}

pub(super) fn generate(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    spec: GasketSpec<'_>,
    out: &mut CompiledEnclosure,
    inputs: GasketInputs<'_>,
) -> Result<(), String> {
    let GasketInputs {
        component_volumes,
        keepouts,
        accepted_contours,
        shell_openings,
        battery_has_gasket_clearance,
    } = inputs;
    let style = spec.style;
    let carrier = effective_carrier(spec);
    let prepared = prepare_gasket_inputs(config, spec);
    let foam = &prepared.foam;
    let settings = &prepared.settings;
    let travel = prepared.travel;
    validate(config, settings, foam, spec, travel)?;
    if dfm::process_profile(config, "top-case") == Some(ManufacturingProcessProfile::Jlc3dpSla) {
        out.diagnostics.push(case_finding(
            "mechanical:gasket-sla-tap", Severity::Warning,
            "SLA resin is brittle. Hand-tap the pilot gently or choose press-fit or captive hardware.",
            vec!["top-case".into()],
        ));
    }
    // Both plated and plateless builds plan base rings from the pre-tab base
    // outline (`out.plate_contours` when available) so plateless PCB tabs
    // are never unioned twice or projected off the PCB.
    let nominal = if let Some(plate) = out.plate_contours.as_ref().filter(|p| !p.is_empty()) {
        plate.clone()
    } else {
        accepted_contours.to_vec()
    };
    let rings = outer_rings(&nominal);
    if rings.is_empty() {
        return Err("Gasket construction needs a nondegenerate outer contour.".into());
    }
    let (tabs, planning_rings) = build_planning_rings_and_tabs(
        document,
        config,
        carrier,
        &rings,
        keepouts,
        shell_openings,
        Some(out),
    )?;
    let (env, caps) = resolve_internal_envelope(
        &EnvelopeContext {
            document,
            config,
            settings,
            spec,
            foam,
            battery_has_gasket_clearance,
        },
        out,
        component_volumes,
        &planning_rings,
        &tabs,
    )?;
    let outer = expanded_outline(&planning_rings, env.outer_offset, document.revision)?;
    if outer.len() != planning_rings.len() {
        return Err(
            "Internal case offsets merge disconnected regions; increase the split clearance."
                .into(),
        );
    }
    let cavity = expanded_outline(&planning_rings, env.cavity_offset, document.revision)?;
    // The bezel window follows the base outline (PCB tabs and their pads stay
    // buried under the bezel, never inside the key window); rails, cavity, and
    // pockets plan against the tabbed planning rings above. Caps already
    // strictly inside the expanded outline add nothing to the union, so skip
    // them before paying for `i_overlay` (~40 of 42 keycaps on dense boards).
    let expanded_front = expanded_outline(&rings, env.front, document.revision)?;
    let live_caps: Vec<Vec<Vec2>> = caps
        .iter()
        .filter(|cap| !contained(cap, &expanded_front))
        .cloned()
        .collect();
    let mut top_opening = union(&expanded_front, &live_caps);
    // An authored blocker narrows the bezel window to gapped keycap slots and
    // keeps blocked regions (and unoccupied slots) solid.
    if let Some(blocker) = spec
        .two_piece
        .as_ref()
        .and_then(|spec| spec.blocker.as_ref())
        && !caps.is_empty()
    {
        top_opening =
            crate::compilers::shared::blocker_windows(document, config, blocker, &top_opening)?;
    }
    // Lane D2 owns post-finalization floor/travel validation; staging keeps
    // only the XY containment check so already-placed components still resolve
    // against the cavity they were planned for.
    for (id, volume) in component_volumes {
        if !contained(&volume.points, &cavity) {
            return Err(format!(
                "Component {id} exceeds the resolved floating clearance envelope; supply a compatible component profile or case dimensions."
            ));
        }
    }
    let pcb_rings = outer_rings(accepted_contours);
    let base_rings: &[Contour] = match carrier {
        GasketCarrier::Pcb => &rings,
        GasketCarrier::Plate if !pcb_rings.is_empty() => &pcb_rings,
        GasketCarrier::Plate => &rings,
    };
    let automatic;
    let mut gasket = InternalGasket {
        document,
        config,
        settings,
        style,
        carrier,
        plate_mode: spec.plate_mode,
        closure: spec.closure,
        compression: spec.compression,
        foam,
        nominal: &nominal,
        rings: &planning_rings,
        base_rings,
        outer: &outer,
        top_opening: &top_opening,
        keepouts,
        closures: vec![],
        user_rail_exclusions: vec![],
        suppressed_rail_ids: vec![],
        suppressed_rail_zones: vec![],
        pcb_tabs: &tabs,
        shell_openings,
        accepted_contours,
        two_piece: spec.two_piece,
        env: &env,
    };
    let shells = gasket.prepare_shells(out);
    gasket.publish_live_outputs(None, None, out);
    gasket.resolve_closures(&caps, &|_| 0., out)?;
    let pair_features = pair_gasket_features(document, config, accepted_contours)?;
    gasket.plan_user_magnetic_rails(
        pair_features.magnetic_rails,
        pair_features.suppressed_magnetic_rails,
        pair_features.remote_linked_rail_ids,
        out,
    )?;
    let projected = &pair_features.gasket_supports;
    let chosen = if gasket.is_magnetic_rails() || gasket.carrier == GasketCarrier::Pcb {
        gasket.resolve_support_layout(projected, out)?
    } else if foam.supports.is_empty() && projected.is_empty() {
        gasket.plan_automatic_layout(&caps, out)?
    } else {
        // Choose closure sites against the automatic suspension before applying
        // anchors. A pad edited at a recovered site must see the same screws in
        // the live draft and the exact build, including when it collides.
        automatic = GasketFoam {
            supports: Vec::new(),
            ..foam.clone()
        };
        gasket.foam = &automatic;
        let mut trial = CompiledEnclosure::default();
        if gasket.plan_automatic_layout(&caps, &mut trial).is_ok()
            && !trial.generation_blocked
            && let Some(mounts) = trial.suggested_mounts.filter(|m| !m.is_empty())
        {
            out.suggested_mounts = Some(mounts);
        }
        gasket.foam = foam;
        gasket.resolve_support_layout(projected, out)?
    };
    if out.generation_blocked {
        return Ok(());
    }
    gasket.build_case(&chosen, shells, out)?;
    // Lane D2 validates motion post-finalization against the real moving PCB
    // body; staging only clears foam overlap here.
    motion::clear_foam_bodies(config, settings, travel, document.revision, &mut out.bodies)?;
    Ok(())
}

impl InternalGasket<'_> {
    fn plan_automatic_layout(
        &mut self,
        caps: &[Vec<Vec2>],
        out: &mut CompiledEnclosure,
    ) -> Result<Vec<planning::PlacedSupport>, String> {
        let prior_findings = out.diagnostics.len();
        let already_blocked = out.generation_blocked;
        let chosen = self.resolve_support_layout(&[], out)?;
        let affected: std::collections::BTreeSet<_> = out.diagnostics[prior_findings..]
            .iter()
            .filter_map(|finding| finding.id.strip_prefix("gasket-coverage:"))
            .collect();
        if !affected.is_empty()
            && !already_blocked
            && out
                .gasket_outputs
                .as_ref()
                .is_some_and(|g| g.supports.iter().all(|support| support.fit_error.is_none()))
        {
            // A first-choice automatic closure can occupy the only opposing run.
            // Redistribute the same hardware on affected halves only. A collision
            // with an authored support stays actionable in the live placement editor.
            let primary_closures = self.closures.clone();
            for offset in [0.5, 0.25, 0.75] {
                let mut trial = CompiledEnclosure::default();
                let shift = |id: &str| if affected.contains(id) { offset } else { 0. };
                if self.resolve_closures(caps, &shift, &mut trial).is_ok()
                    && let Ok(supports) = self.resolve_support_layout(&[], &mut trial)
                    && !trial.generation_blocked
                {
                    let trial_gasket = trial.gasket_outputs.unwrap_or_default();
                    let out_gasket = out.gasket_outputs.get_or_insert_with(Default::default);
                    out_gasket.tracks = trial_gasket.tracks;
                    out_gasket.supports = trial_gasket.supports;
                    out.suggested_mounts = trial.suggested_mounts;
                    out.diagnostics.truncate(prior_findings);
                    out.diagnostics.extend(trial.diagnostics);
                    out.generation_blocked = false;
                    return Ok(supports);
                }
            }
            self.closures = primary_closures;
        }
        Ok(chosen)
    }
}
