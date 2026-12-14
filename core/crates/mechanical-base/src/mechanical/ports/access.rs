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

/// Whether an insert pocket can contain the swept corridor plus DFM side walls
/// and full height: `(fits, corridor_width, corridor_height)`. Widths/heights
/// are the settled port opening spans (already padded + traveled).
pub fn insert_fits_port(
    insert: &PortInsertSpec,
    corridor_width: f64,
    corridor_height: f64,
    min_wall: f64,
) -> (bool, f64, f64) {
    let fits = corridor_width.is_finite()
        && corridor_height.is_finite()
        && corridor_width + 2.0 * min_wall <= insert.width + 1e-9
        && corridor_height <= insert.height + 1e-9;
    (fits, corridor_width, corridor_height)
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

/// Independent stock check: the union of `PortCutout` spans across `bodies` must
/// cover the swept `port` span with no gap at seams and no sub-`min_floor` film
/// against a body face. Ops-level only (no prepared IR); the coordinator wires
/// the prepared-geometry motion validation (travel extremes against mesh stock)
/// after merge.
pub fn verify_corridor_clear(
    bodies: &[CaseIR],
    port: &super::AutoPort,
    min_floor: f64,
) -> Result<(), String> {
    let opening = &port.opening;
    if !opening.z.is_finite() || !opening.height.is_finite() || opening.height <= 0.0 {
        return Err("Port span is degenerate.".into());
    }
    let top = opening.z + opening.height;
    let mut spans: Vec<(f64, f64)> = Vec::new();
    for body in bodies {
        let side_panel_usb = body.body.role == BodyRole::SidePanel && port.cable.is_some();
        if body.body.role.is_soft_element()
            || (!super::is_walled_enclosure_body(body) && !side_panel_usb)
        {
            continue;
        }
        let (body_lo, body_hi) = match datums::body_z_span(body) {
            Some(span) => span,
            None => continue,
        };
        let overlap_lo = opening.z.max(body_lo);
        let overlap_hi = top.min(body_hi);
        if overlap_hi <= overlap_lo {
            continue;
        }
        let mut covered: Vec<(f64, f64)> = body
            .body
            .ops
            .iter()
            .filter_map(|op| match op {
                BodyOp::SubtractPrism {
                    z_min,
                    z_max,
                    semantic: Some(FeatureSemantic::PortCutout),
                    ..
                } => Some((*z_min, *z_max)),
                _ => None,
            })
            .filter(|(lo, hi)| *hi > overlap_lo && *lo < overlap_hi)
            .collect();
        if covered.is_empty() {
            return Err(format!(
                "Body '{}' straddles the port ({overlap_lo:.2}..{overlap_hi:.2} mm) but carries no port cut.",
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
        // Thin-film guard: a cut edge stopping short of a body face by less
        // than `min_floor` must have snapped to that face instead.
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
        spans.push((overlap_lo, overlap_hi));
    }
    if spans.is_empty() {
        return Err("Port straddles no body.".into());
    }
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut cursor = opening.z;
    for (lo, hi) in spans {
        if lo > cursor + 1e-6 {
            return Err(format!(
                "Cable corridor leaves {gap:.2} mm of uncut stock at {cursor:.2} mm across the seam.",
                gap = lo - cursor,
            ));
        }
        cursor = cursor.max(hi);
    }
    if cursor < top - 1e-6 {
        return Err(format!(
            "Cable corridor leaves {:.2} mm of uncut stock at its top.",
            top - cursor,
        ));
    }
    Ok(())
}
