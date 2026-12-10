//! Versioned internal plate-tab construction. Legacy projects never enter this path.
use super::shared::*;
use crate::geometry2d::polygon_within_contours as contained;
use crate::mechanical::dfm;
use crate::mechanical::keepouts::KeepoutMap;
use crate::mechanical::types::expanded_outline;
use crate::model::*;
mod assembly;
mod constants;
mod envelope;
mod magnetic_rails;
pub mod motion;
mod placement;
mod planning;
mod state;
mod styles;
mod tabs;
mod validation;

use constants::effective_carrier;
use envelope::{EnvelopeContext, resolve_horizontal_envelope, resolve_internal_envelope};
use planning::{magnet_closure_sites_for_regions, magnet_pocket_dims};
use state::InternalGasket;
use tabs::{PcbTab, placed_pcb_tabs, synthesize_pcb_tabs};
use validation::{retainer_installation, validate};

pub struct GasketInputs<'a> {
    pub component_volumes: &'a [(String, CaseOpening)],
    pub keepouts: &'a KeepoutMap,
    pub accepted_contours: &'a [Contour],
    pub resolve_author: crate::mechanical::inputs::ResolveAuthorAssembly<'a>,
}

pub fn reconcile_installation(config: &mut MechanicalConfiguration) {
    if let Some(installation) = retainer_installation(config)
        && let Some(settings) = &mut config.internal_gasket
    {
        settings.hardware.installation = installation;
    }
}

struct PreparedInputs {
    foam: MechanicalGasketLayout,
    settings: InternalGasketConfiguration,
    travel: f64,
}

fn prepare_gasket_inputs(
    config: &MechanicalConfiguration,
    settings: &InternalGasketConfiguration,
    spec: GasketSpec<'_>,
) -> PreparedInputs {
    let defaults = fallback_gasket_layout();
    let base_foam = config.gasket_layout.as_ref().unwrap_or(&defaults);
    // An explicit compression spec overrides pad thickness, preload, bottom-out
    // limit, and tolerance; user-authored supports and materials carry over.
    let foam = match spec.compression {
        Some(compression) => MechanicalGasketLayout {
            thickness: compression.free_thickness_mm,
            compression: compression.preload_ratio,
            adhesive_thickness: None,
            minimum_foam_thickness: Some(
                compression.free_thickness_mm * (1. - compression.max_compression_ratio),
            ),
            ..base_foam.clone()
        },
        None => base_foam.clone(),
    };
    let mut default = crate::mechanical::profiles::default_internal_gasket().hardware;
    default.installation = settings.hardware.installation.clone();
    let mut reconciled = settings.clone();
    if settings.hardware == default
        && let Some(installation) = retainer_installation(config)
    {
        reconciled.hardware.installation = installation;
    }
    if let Some(compression) = spec.compression {
        reconciled.tolerance = compression.tolerance_mm;
    }
    let travel = spec
        .compression
        .map(|compression| compression.downward_travel_mm)
        .unwrap_or(config.gasket_travel.unwrap_or(INTERNAL_GASKET_TRAVEL));
    PreparedInputs {
        foam,
        settings: reconciled,
        travel,
    }
}

fn build_planning_rings_and_tabs(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    carrier: GasketCarrier,
    rings: &[Contour],
    keepouts: &KeepoutMap,
    openings: &[CaseOpening],
    missing_tab_diag: Option<&mut MechanicalAssembly>,
) -> Result<(Vec<PcbTab>, Vec<Contour>), String> {
    if carrier != GasketCarrier::Pcb {
        return Ok((Vec::new(), rings.to_vec()));
    }
    let discovered = placed_pcb_tabs(document, config, rings)?;
    let tabs = if discovered.is_empty() {
        if let Some(result) = missing_tab_diag {
            result.diagnostics.push(case_finding(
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

/// Canonical perimeter sites eligible for discrete magnet closures, computed with
/// the same carrier, tab, envelope, cap, and minimum-wall rules as the compiler.
#[allow(clippy::too_many_arguments)]
pub fn magnet_closure_sites(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    accepted_contours: &[Contour],
    nominal_plate: &[Contour],
    openings: &[CaseOpening],
    keepouts: &KeepoutMap,
    component_volumes: &[(String, CaseOpening)],
    assembly_outer: &[Contour],
) -> Vec<MagnetClosureSite> {
    let Some(EnclosureArchitecture::Gasket {
        style,
        carrier,
        plate_mode,
        compression,
        closure: closure @ Some(CaseClosureSpec::Magnets { .. }),
        two_piece,
    }) = config.architecture.as_ref()
    else {
        return Vec::new();
    };
    let Some((pocket_diameter, _, _)) = magnet_pocket_dims(closure.as_ref()) else {
        return Vec::new();
    };
    let spec = GasketSpec {
        style: *style,
        carrier: *carrier,
        plate_mode: *plate_mode,
        compression: compression.as_ref(),
        closure: closure.as_ref(),
        two_piece: two_piece.as_ref(),
    };
    let default_settings = super::super::profiles::default_internal_gasket();
    let raw_settings = config.internal_gasket.as_ref().unwrap_or(&default_settings);
    let prepared = prepare_gasket_inputs(config, raw_settings, spec);
    let nominal = if !nominal_plate.is_empty() {
        nominal_plate
    } else {
        accepted_contours
    };
    let rings = outer_rings(nominal);
    if rings.is_empty() {
        return Vec::new();
    }
    let effective_carrier = effective_carrier(spec);
    let Ok((tabs, planning_rings)) = build_planning_rings_and_tabs(
        document,
        config,
        effective_carrier,
        &rings,
        keepouts,
        openings,
        None,
    ) else {
        return Vec::new();
    };
    let Ok((h_env, caps)) = resolve_horizontal_envelope(
        &EnvelopeContext {
            document,
            config,
            settings: &prepared.settings,
            spec,
            foam: &prepared.foam,
        },
        component_volumes,
        &planning_rings,
        &tabs,
    ) else {
        return Vec::new();
    };
    let outer_fallback;
    let outer = if assembly_outer.len() == planning_rings.len() {
        assembly_outer
    } else {
        let Ok(built) = expanded_outline(&planning_rings, h_env.outer_offset, document.revision)
        else {
            return Vec::new();
        };
        if built.len() != planning_rings.len() {
            return Vec::new();
        }
        outer_fallback = built;
        &outer_fallback
    };
    let pcb_rings = outer_rings(accepted_contours);
    let base_rings: &[Contour] = match effective_carrier {
        GasketCarrier::Pcb => &rings,
        GasketCarrier::Plate if !pcb_rings.is_empty() => &pcb_rings,
        GasketCarrier::Plate => &rings,
    };
    magnet_closure_sites_for_regions(
        document,
        &config.board_id,
        &planning_rings,
        outer,
        base_rings,
        effective_carrier,
        h_env.rail_inner,
        h_env.outer_offset,
        h_env.groove_inner_offset,
        h_env.clearance,
        prepared.settings.tolerance,
        &caps,
        pocket_diameter,
    )
}

pub(super) fn generate(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    settings: &InternalGasketConfiguration,
    spec: GasketSpec<'_>,
    result: &mut MechanicalAssembly,
    inputs: GasketInputs<'_>,
) -> Result<(), String> {
    let GasketInputs {
        component_volumes,
        keepouts,
        accepted_contours,
        resolve_author,
    } = inputs;
    let style = spec.style;
    let carrier = effective_carrier(spec);
    let prepared = prepare_gasket_inputs(config, settings, spec);
    let foam = &prepared.foam;
    let settings = &prepared.settings;
    let travel = prepared.travel;
    validate(config, settings, foam, spec, travel)?;
    if dfm::process_profile(config, "top-case") == Some(ManufacturingProcessProfile::Jlc3dpSla) {
        result.diagnostics.push(case_finding(
            "mechanical:gasket-sla-tap", Severity::Warning,
            "SLA resin is brittle. Hand-tap the pilot gently or choose press-fit or captive hardware.",
            vec!["top-case".into()],
        ));
    }
    // Both plated and plateless builds plan base rings from the pre-tab base
    // outline (`result.plate_contours` when available) so plateless PCB tabs
    // are never unioned twice or projected off the PCB.
    let nominal = if !result.plate_contours.is_empty() {
        result.plate_contours.clone()
    } else {
        accepted_contours.to_vec()
    };
    let rings = outer_rings(&nominal);
    if rings.is_empty() {
        return Err("Gasket construction needs a nondegenerate outer contour.".into());
    }
    let openings = result
        .case
        .bodies
        .iter()
        .find(|b| b.body.id == "bottom")
        .and_then(|b| b.body.openings.clone())
        .unwrap_or_default();
    let (tabs, planning_rings) = build_planning_rings_and_tabs(
        document,
        config,
        carrier,
        &rings,
        keepouts,
        &openings,
        Some(result),
    )?;
    let (env, caps) = resolve_internal_envelope(
        &EnvelopeContext {
            document,
            config,
            settings,
            spec,
            foam,
        },
        result,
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
        let cap_contours: Vec<Contour> = caps
            .iter()
            .map(|points| Contour {
                hole: false,
                points: points.clone(),
            })
            .collect();
        let windows = expanded_outline(&cap_contours, blocker.gap_mm, document.revision)?;
        let mut windowed = crate::geometry2d::shapes_ref_to_contours(&crate::geometry::overlay(
            &crate::geometry2d::paths(&windows),
            &crate::geometry2d::paths(&top_opening),
            crate::geometry::BooleanOverlayRule::Intersect,
        ));
        for region in &blocker.blocked_regions {
            windowed = crate::geometry2d::subtract_polygon(&windowed, region);
        }
        top_opening = windowed;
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
        shell_openings: &openings,
        env: &env,
    };
    gasket.resolve_closures(&caps, &|_| 0., result)?;
    let pair_features = pair_gasket_features(document, config, accepted_contours, resolve_author)?;
    gasket.plan_user_magnetic_rails(
        pair_features.magnetic_rails,
        pair_features.suppressed_magnetic_rails,
        pair_features.remote_linked_rail_ids,
        result,
    )?;
    let projected = &pair_features.gasket_supports;
    let chosen = if gasket.is_magnetic_rails() || gasket.carrier == GasketCarrier::Pcb {
        gasket.resolve_support_layout(projected, result)?
    } else if foam.supports.is_empty() && projected.is_empty() {
        gasket.plan_automatic_layout(&caps, result)?
    } else {
        // Choose closure sites against the automatic suspension before applying
        // anchors. A pad edited at a recovered site must see the same screws in
        // the live draft and the exact build, including when it collides.
        automatic = MechanicalGasketLayout {
            supports: Vec::new(),
            ..foam.clone()
        };
        gasket.foam = &automatic;
        let mut trial = crate::mechanical::profiles::empty_assembly(result.revision, &[]);
        if gasket.plan_automatic_layout(&caps, &mut trial).is_ok()
            && !trial.generation_blocked
            && !trial.suggested_mounts.is_empty()
        {
            result.suggested_mounts = trial.suggested_mounts;
        }
        gasket.foam = foam;
        gasket.resolve_support_layout(projected, result)?
    };
    if result.generation_blocked {
        return Ok(());
    }
    gasket.build_case(&chosen, openings.clone(), result)?;
    // Lane D2 validates motion post-finalization against the real moving PCB
    // body; staging only clears foam overlap here.
    motion::clear_foam(config, settings, result)?;
    Ok(())
}

impl InternalGasket<'_> {
    fn plan_automatic_layout(
        &mut self,
        caps: &[Vec<Vec2>],
        result: &mut MechanicalAssembly,
    ) -> Result<Vec<planning::PlacedSupport>, String> {
        let prior_findings = result.diagnostics.len();
        let already_blocked = result.generation_blocked;
        let chosen = self.resolve_support_layout(&[], result)?;
        let affected: std::collections::BTreeSet<_> = result.diagnostics[prior_findings..]
            .iter()
            .filter_map(|finding| finding.id.strip_prefix("gasket-coverage:"))
            .collect();
        if !affected.is_empty()
            && !already_blocked
            && result
                .gasket_supports
                .iter()
                .all(|support| support.fit_error.is_none())
        {
            // A first-choice automatic closure can occupy the only opposing run.
            // Redistribute the same hardware on affected halves only. A collision
            // with an authored support stays actionable in the live placement editor.
            let primary_closures = self.closures.clone();
            for offset in [0.5, 0.25, 0.75] {
                let mut trial = crate::mechanical::profiles::empty_assembly(result.revision, &[]);
                let shift = |id: &str| if affected.contains(id) { offset } else { 0. };
                if self.resolve_closures(caps, &shift, &mut trial).is_ok()
                    && let Ok(supports) = self.resolve_support_layout(&[], &mut trial)
                    && !trial.generation_blocked
                {
                    result.gasket_tracks = trial.gasket_tracks;
                    result.gasket_supports = trial.gasket_supports;
                    result.suggested_mounts = trial.suggested_mounts;
                    result.diagnostics.truncate(prior_findings);
                    result.diagnostics.extend(trial.diagnostics);
                    result.generation_blocked = false;
                    return Ok(supports);
                }
            }
            self.closures = primary_closures;
        }
        Ok(chosen)
    }
}
