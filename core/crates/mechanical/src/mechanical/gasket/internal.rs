//! Versioned internal plate-tab construction. Legacy projects never enter this path.
use super::*;
use crate::geometry2d::{
    point_segment_distance, points_bounds, polygon_within_contours as contained,
};
use crate::mechanical::keepouts::KeepoutMap;
mod assembly;
mod envelope;
mod motion;
mod placement;
mod planning;
mod styles;
mod tabs;
mod validation;

use envelope::{
    InternalEnvelope, closure_land, inset_plate_contours, magnet_land, resolve_internal_envelope,
    tag_last_gasket_body,
};
use tabs::{
    PcbTab, candidates, keycap_envelopes, nearest, placed_pcb_tabs, reflect, required_offset,
    synthesize_pcb_tabs,
};
use validation::{effective_carrier, remaining_wall, retainer_installation, validate};

const MAX_SUPPORTS: usize = 64;
const CLOSURE_SPACING_MM: f64 = 120.;
const MAX_AUTOMATIC_CLOSURES: usize = 64;
const CLOSURE_END_PREFERENCE_MM: f64 = 20.;
const TAB_MARGIN: f64 = 0.5;
const ROOT_OVERLAP: f64 = 0.6;
const SOCK_WALL: f64 = 0.4;
const RETAINER_PIN_RADIUS: f64 = 1.0;
const LEAF_SLOT_WIDTH: f64 = 1.0;
const LEAF_SLOT_INWARD: f64 = 1.0;
// The preparer quantizes both boundaries to 0.001 mm; reserve both roundings.
const OFFSET_GRID_ALLOWANCE: f64 = 0.002;
// Default bezel top (from `pcb_top`) for floating-gasket builds without an
// explicit `TwoPieceSpec`: plated frames the switches, plateless sits lower.
const PLATED_BEZEL_TOP_MM: f64 = 8.5;
const PLATELESS_BEZEL_TOP_MM: f64 = 8.0;
// O-ring cord bites the carrier edge by this radial interference per side
// (plan §2.9: 0.25–0.40 mm/side).
const O_RING_INTERFERENCE_MM: f64 = 0.3;
// Magnet pocket diametral glue/fit allowance (plan §3.4: Ø3.1 pockets for
// Ø3 mm magnets).
const MAGNET_POCKET_ALLOWANCE_MM: f64 = 0.1;
// Minimum solid wall around a magnet pocket and blind roof over one.
const MAGNET_MIN_WALL_MM: f64 = 1.0;
// Synthesized PCB tab contact pad inside the shared canonical tab solid.
const SYNTH_TAB_PAD_LENGTH_MM: f64 = 12.0;
const SYNTH_TAB_PAD_WIDTH_MM: f64 = 3.0;
// Floor hard-stop boss footprint diameter.
const HARD_STOP_DIAMETER_MM: f64 = 6.0;

pub(in crate::mechanical) fn reconcile_installation(config: &mut MechanicalConfiguration) {
    if let Some(installation) = retainer_installation(config)
        && let Some(settings) = &mut config.internal_gasket
    {
        settings.hardware.installation = installation;
    }
}

struct InternalGasket<'a> {
    document: &'a ProjectDoc,
    config: &'a MechanicalConfiguration,
    settings: &'a InternalGasketConfiguration,
    style: GasketStyle,
    carrier: GasketCarrier,
    plate_mode: PlateMode,
    closure: Option<&'a CaseClosureSpec>,
    compression: Option<&'a GasketCompressionSpec>,
    foam: &'a MechanicalGasketLayout,
    nominal: &'a [Contour],
    rings: &'a [Contour],
    /// Pre-tab base rings: tower footprints overlap the tab solids they carry
    /// by design, so concavity checks run against the base outline instead.
    base_rings: &'a [Contour],
    outer: &'a [Contour],
    top_opening: &'a [Contour],
    keepouts: &'a KeepoutMap,
    closures: Vec<(String, Candidate)>,
    pcb_tabs: &'a [PcbTab],
    shell_openings: &'a [CaseOpening],
    env: &'a InternalEnvelope,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn generate(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    settings: &InternalGasketConfiguration,
    spec: GasketSpec<'_>,
    result: &mut MechanicalAssembly,
    component_volumes: &[(String, CaseOpening)],
    keepouts: &KeepoutMap,
    accepted_contours: &[Contour],
) -> Result<(), String> {
    let style = spec.style;
    let carrier = effective_carrier(spec);
    let defaults = fallback_gasket_layout();
    let base_foam = config.gasket_layout.as_ref().unwrap_or(&defaults);
    // An explicit compression spec overrides pad thickness, preload, bottom-out
    // limit, and tolerance; user-authored supports and materials carry over.
    let foam_owned;
    let foam = match spec.compression {
        Some(compression) => {
            foam_owned = MechanicalGasketLayout {
                thickness: compression.free_thickness_mm,
                compression: compression.preload_ratio,
                adhesive_thickness: None,
                minimum_foam_thickness: Some(
                    compression.free_thickness_mm * (1. - compression.max_compression_ratio),
                ),
                ..base_foam.clone()
            };
            &foam_owned
        }
        None => base_foam,
    };
    let mut reconciled;
    let mut default = crate::mechanical::default_internal_gasket().hardware;
    default.installation = settings.hardware.installation.clone();
    let settings = if settings.hardware == default {
        reconciled = settings.clone();
        if let Some(installation) = retainer_installation(config) {
            reconciled.hardware.installation = installation;
        }
        &reconciled
    } else {
        settings
    };
    let tolerance_owned;
    let settings = match spec.compression {
        Some(compression) => {
            tolerance_owned = InternalGasketConfiguration {
                tolerance: compression.tolerance_mm,
                ..settings.clone()
            };
            &tolerance_owned
        }
        None => settings,
    };
    let travel = spec
        .compression
        .map(|compression| compression.downward_travel_mm)
        .unwrap_or(config.gasket_travel.unwrap_or(INTERNAL_GASKET_TRAVEL));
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
    // PCB-carried gaskets suspend from resolved tab parts, or from canonical
    // synthesized tabs when the board carries none yet (with an actionable
    // synchronization warning). The planning rings union every tab solid so
    // rails, cavity, and pockets clear them even when the accepted outline
    // predates the tabs.
    let no_tabs = Vec::new();
    let tabs;
    let planning_rings;
    if carrier == GasketCarrier::Pcb {
        let discovered = placed_pcb_tabs(document, config, &rings)?;
        tabs = if discovered.is_empty() {
            result.diagnostics.push(case_finding(
                "mechanical:pcb-gasket-tabs-missing",
                Severity::Warning,
                "Floating-PCB gasket synthesized preview tabs because no BoardStudio:GasketTab footprints are placed on the PCB; generate or place gasket tabs before manufacturing so PCB and case stay synchronized.",
                vec![config.board_id.clone()],
            ));
            synthesize_pcb_tabs(&rings, keepouts, &openings)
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
        planning_rings = planned;
    } else {
        tabs = no_tabs;
        planning_rings = rings.clone();
    }
    let (env, caps) = resolve_internal_envelope(
        document,
        config,
        settings,
        spec,
        foam,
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
        base_rings: &rings,
        outer: &outer,
        top_opening: &top_opening,
        keepouts,
        closures: vec![],
        pcb_tabs: &tabs,
        shell_openings: &openings,
        env: &env,
    };
    gasket.resolve_closures(&caps, result)?;
    let projected = pair_supports(document, config, accepted_contours)?;
    let mut chosen = gasket.plan_supports(projected, result)?;
    gasket.reconcile_mirrors(&mut chosen, result)?;
    gasket.validate_layout(&chosen, result);
    if result.generation_blocked {
        return Ok(());
    }
    gasket.build_case(&chosen, openings.clone(), result)?;
    // Lane D2 validates motion post-finalization against the real moving PCB
    // body; staging only clears foam overlap here.
    motion::clear_foam(config, settings, result)?;
    Ok(())
}
