//! Swept USB-C cable corridor (Wave 1 Lane B, Workstream B1–B3).
//!
//! [`PortInterface`] stays the connector datum (receptacle center via `at`,
//! mating axis via `out`); [`CableAccessSpec`] adds the plug nose, overmold/boot,
//! seating offset, and recess limit. This module resolves the effective cable spec
//! (explicit override or bundled-MCU practical default), derives the swept opening
//! that covers both receptacle and overmold, and validates recess/DFM blocks.
//!
//! Stack seam: connector Z still comes from the existing
//! `clearance::part_z_offset_mm` stack offset. The coordinator integrates the Lane A
//! `ResolvedPartMount` board datum after merge; this module takes the offset as an
//! input so the swap is a one-line rewire.
//!
//! Non-USB ports (TRRS, switches, custom without `cable_access` on non-controller
//! definitions) return `None` from [`effective_cable_access`] and keep legacy
//! receptacle-only geometry.

use crate::mechanical::{datums, types};
use crate::model::*;
use boardstudio_contracts::{CableAccessSpec, PortInterface};

/// Whether `interface` on `definition` needs a swept overmold corridor.
///
/// Explicit `cable_access` always wins (custom USB-C opt-in). Bundled MCU USB
/// (`is_controller` + stable `usb-c`/`usb` IDs) gets the practical default.
/// Everything else stays receptacle-only.
pub fn is_usb_c_port(interface: &PortInterface, definition: &PartDefinition) -> bool {
    if interface.cable_access.is_some() {
        return true;
    }
    if !super::is_controller(definition) {
        return false;
    }
    matches!(interface.id.as_str(), "usb-c" | "usb")
        || interface.label.eq_ignore_ascii_case("USB-C")
        || interface.label.eq_ignore_ascii_case("USB")
}

/// Effective cable spec: explicit override, bundled-MCU default, or `None` for
/// non-USB (legacy receptacle-only).
pub fn effective_cable_access(
    interface: &PortInterface,
    definition: &PartDefinition,
) -> Option<CableAccessSpec> {
    if let Some(spec) = interface.cable_access {
        return Some(spec);
    }
    is_usb_c_port(interface, definition).then(CableAccessSpec::usb_c_default)
}

/// Swept opening dims covering both receptacle and overmold (before fit `pad`
/// and gasket travel): `(width, bottom_offset, height)` relative to the mounting
/// face. The overmold centers on the receptacle center so the plug axis stays
/// aligned; the span covers whichever envelope is larger in each direction.
pub fn swept_dimensions(
    receptacle_width: f64,
    receptacle_bottom: f64,
    receptacle_height: f64,
    cable: Option<CableAccessSpec>,
) -> (f64, f64, f64) {
    let Some(cable) = cable else {
        return (receptacle_width, receptacle_bottom, receptacle_height);
    };
    let (over_w, over_h) = cable.effective_overmold_mm();
    let width = receptacle_width.max(over_w);
    let center = receptacle_bottom + receptacle_height / 2.0;
    let over_bottom = center - over_h / 2.0;
    let over_top = center + over_h / 2.0;
    let receptacle_top = receptacle_bottom + receptacle_height;
    let bottom = receptacle_bottom.min(over_bottom);
    let top = receptacle_top.max(over_top);
    (width, bottom, top - bottom)
}

/// Fit allowance for one sweep: `0.5 mm` when gasket travel is active, else
/// `0.2 mm`, each floored by `clearance`. Shared by board ports, fixed bays,
/// and USB roof footprints so all three agree.
pub fn fit_pad(clearance: f64, travel: (f64, f64, f64)) -> f64 {
    if travel.0 > 0.0 || travel.1 > 0.0 || travel.2 > 0.0 {
        clearance.max(0.50)
    } else {
        clearance.max(0.2)
    }
}

/// Final swept aperture `(width, bottom_world, top_world)` for one port.
///
/// The receptacle keeps its fit allowance (`fit_pad` on all sides, then
/// gasket `travel` once vertically); the USB overmold (default `13.35 x 7.5`
/// or custom override) is already a finished envelope centered on the plug
/// axis, so it takes no duplicate pad — only travel. Non-USB (`cable: None`)
/// keeps legacy receptacle + pad + travel. `base_z` is the mounting-face world
/// Z (`z_offset` on top, `-pcb_thickness - z_offset` underneath, bay floor +
/// thickness for fixed bays); `is_underside` mirrors the local span downward
/// while travel stays in world Z (board-down extends the bottom).
///
/// Untraveled USB therefore settles exactly to the overmold (`13.35 x 7.5`
/// default, custom dims for overrides) whenever it covers the padded
/// receptacle; only travel grows it. All sweep sites (board `openings`,
/// fixed daughterboard bays, `usb_relief` footprints) call this once.
#[allow(clippy::too_many_arguments)]
pub fn swept_aperture(
    receptacle_width: f64,
    receptacle_bottom: f64,
    receptacle_height: f64,
    cable: Option<CableAccessSpec>,
    fit_pad: f64,
    travel: (f64, f64, f64),
    is_underside: bool,
    base_z: f64,
) -> (f64, f64, f64) {
    // Pad the receptacle symmetrically (center unchanged), then union with the
    // finished overmold envelope via the shared helper.
    let (width, lo, span) = swept_dimensions(
        receptacle_width + 2.0 * fit_pad,
        receptacle_bottom - fit_pad,
        receptacle_height + 2.0 * fit_pad,
        cable,
    );
    let hi = lo + span;
    let (down, up, tol) = travel;
    if is_underside {
        (width, base_z - hi - down - tol, base_z - lo + up + tol)
    } else {
        (width, base_z + lo - down - tol, base_z + hi + up + tol)
    }
}

/// Blocking recess check: `reach` is the plan distance from receptacle face to
/// exterior wall. Returns an `Error` finding when the wall sits deeper than
/// `max_recess_mm` (the boot cannot seat); `None` otherwise.
///
/// When `reach` exceeds `seating_offset_mm` the overmold shoulder sits inside
/// the wall, so the full overmold width is carried inward across the whole
/// corridor (the rectangular [`BodyOp::SubtractPrism`] already does this).
pub fn check_recess(part_id: &str, reach: f64, cable: CableAccessSpec) -> Option<Finding> {
    if reach.is_finite() && reach > cable.max_recess_mm {
        Some(types::case_finding(
            format!("mechanical:usb-recess-blocked:{part_id}"),
            Severity::Error,
            format!(
                "USB-C port recess {reach:.2} mm exceeds the {max:.2} mm maximum; move '{part_id}' closer to the edge or raise the cable max recess.",
                max = cable.max_recess_mm,
            ),
            vec![part_id.to_string()],
        ))
    } else {
        None
    }
}

/// Whether an insert pocket can contain the swept corridor plus DFM walls:
/// `(fits, corridor_width, corridor_height)`. Widths/heights are the settled
/// port opening spans (already swept + traveled). Both USB and non-USB need
/// side cheeks (`width + 2*wall`); USB additionally needs printable top and
/// bottom bridges (`height + 2*wall`) so the through-aperture leaves connected
/// stock instead of two loose cheeks. Non-USB keeps the legacy height fit
/// (`height <= insert`) so existing TRRS/switch inserts still settle.
pub fn insert_fits_port(
    insert: &PortInsertSpec,
    corridor_width: f64,
    corridor_height: f64,
    min_wall: f64,
    is_usb: bool,
) -> (bool, f64, f64) {
    let height_fits = if is_usb {
        corridor_height + 2.0 * min_wall <= insert.height + 1e-9
    } else {
        corridor_height <= insert.height + 1e-9
    };
    let fits = corridor_width.is_finite()
        && corridor_height.is_finite()
        && corridor_width + 2.0 * min_wall <= insert.width + 1e-9
        && height_fits;
    (fits, corridor_width, corridor_height)
}

/// Blocking USB obstruction diagnostic: a switch or component volume overlaps
/// the settled cable corridor in XY + Z. Non-USB keeps the legacy skip warning.
pub fn obstruction_blocked_finding(part_id: &str) -> Finding {
    types::case_finding(
        format!("mechanical:usb-obstructed:{part_id}"),
        Severity::Error,
        format!(
            "USB-C port '{part_id}' access path is obstructed by a switch or component; move '{part_id}' or the obstruction so the boot seats.",
        ),
        vec![part_id.to_string()],
    )
}

/// Blocking insert-clash diagnostic (emitted when [`insert_fits_port`] fails);
/// the insert stays a solid blank without a through-aperture.
pub fn insert_clash_finding(
    insert: &PortInsertSpec,
    corridor_width: f64,
    corridor_height: f64,
    targets: Vec<String>,
) -> Finding {
    types::case_finding(
        format!("mechanical:port-insert-blocked:{}", insert.id),
        Severity::Error,
        format!(
            "Port insert {} ({} x {} mm) cannot contain the {:.2} x {:.2} mm cable corridor plus DFM walls; enlarge the insert or remove it so the housing pocket stays open.",
            insert.id, insert.width, insert.height, corridor_width, corridor_height,
        ),
        targets,
    )
}

/// Blocking missing-wall diagnostic for USB corridors that straddle no body
/// (no wall stock at the swept Z to cut); non-USB keeps the legacy skip warning.
pub fn missing_wall_finding(part_id: &str, max_reach: f64) -> Finding {
    types::case_finding(
        format!("mechanical:usb-wall-blocked:{part_id}"),
        Severity::Error,
        format!(
            "USB-C port '{part_id}' reaches no enclosure wall within {max_reach} mm at its swept height; add wall stock at that Z or move the connector.",
        ),
        vec![part_id.to_string()],
    )
}

/// Independent stock check: every body the corridor actually crosses (XY wall
/// reach + Z overlap via [`super::straddled_bodies`]) must carry `PortCutout`
/// prisms that overlap the corridor in XY and cover its own Z share with no
/// gap and no sub-floor film against its own faces (per-body
/// `min_pocket_floor`). Free air — above an open-top notch, below an open
/// bottom, or in gaps between bodies — is not stock and needs no cut.
/// Ops-level only (no prepared IR); Wave 4 wires the prepared-geometry motion
/// validation (travel extremes against mesh stock).
pub fn verify_corridor_clear(
    bodies: &[CaseIR],
    port: &super::AutoPort,
    config: &MechanicalConfiguration,
) -> Result<(), String> {
    let opening = &port.opening;
    if !opening.z.is_finite() || !opening.height.is_finite() || opening.height <= 0.0 {
        return Err("Port span is degenerate.".into());
    }
    // Only bodies the corridor truly intersects (XY wall crossing + Z stock);
    // unrelated bodies at the same Z never satisfy or fail the check.
    let straddled = super::straddled_bodies(bodies, port);
    if straddled.is_empty() {
        return Err("Port straddles no body.".into());
    }
    for (index, overlap_lo, overlap_hi) in straddled {
        let body = &bodies[index];
        let (body_lo, body_hi) = match datums::body_z_span(body) {
            Some(span) => span,
            None => continue,
        };
        let min_floor = super::min_pocket_floor(body, config);
        // Cuts must overlap the corridor in XY (exact arc-aware test) as well
        // as the body's Z share; decoy cuts elsewhere at the same Z are ignored.
        let mut covered: Vec<(f64, f64)> = body
            .body
            .ops
            .iter()
            .filter_map(|op| match op {
                BodyOp::SubtractPrism {
                    ring,
                    z_min,
                    z_max,
                    semantic: Some(FeatureSemantic::PortCutout),
                    ..
                } => {
                    if *z_max <= overlap_lo || *z_min >= overlap_hi {
                        return None;
                    }
                    if !crate::geometry::exact_ring_overlaps_polygon(ring, &opening.points) {
                        return None;
                    }
                    Some((*z_min, *z_max))
                }
                _ => None,
            })
            .collect();
        if covered.is_empty() {
            return Err(format!(
                "Body '{}' straddles the port ({overlap_lo:.2}..{overlap_hi:.2} mm) but carries no port cut overlapping the corridor.",
                body.body.id,
            ));
        }
        covered.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut cursor = overlap_lo;
        for (lo, hi) in &covered {
            if *lo > cursor + 1e-6 {
                return Err(format!(
                    "Body '{}' leaves {:.2} mm of uncut stock at {:.2} mm inside the cable corridor.",
                    body.body.id,
                    lo - cursor,
                    cursor,
                ));
            }
            cursor = cursor.max(*hi);
            if cursor >= overlap_hi - 1e-9 {
                break;
            }
        }
        if cursor < overlap_hi - 1e-6 {
            return Err(format!(
                "Body '{}' leaves {:.2} mm of uncut stock at the top of its port share.",
                body.body.id,
                overlap_hi - cursor,
            ));
        }
        // Thin-film guard per body: a cut edge stopping short of its own face
        // by less than its own printable floor must have snapped to it.
        for (lo, hi) in &covered {
            if *lo > body_lo + 1e-9 && *lo < overlap_lo + 1e-6 && *lo - body_lo < min_floor - 1e-9 {
                return Err(format!(
                    "Body '{}' leaves a {:.2} mm film below its port cut; it must snap to {:.2} mm.",
                    body.body.id,
                    lo - body_lo,
                    body_lo,
                ));
            }
            if *hi < body_hi - 1e-9 && *hi > overlap_hi - 1e-6 && body_hi - *hi < min_floor - 1e-9 {
                return Err(format!(
                    "Body '{}' leaves a {:.2} mm film above its port cut; it must snap to {:.2} mm.",
                    body.body.id,
                    body_hi - hi,
                    body_hi,
                ));
            }
        }
    }
    Ok(())
}
