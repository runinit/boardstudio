//! Two-piece enclosure profile helpers: bezel windows, fastener lands, and
//! closure/suspension site resolution on the shared 2D contour grid.

use super::super::mounts;
use super::super::shared::{
    CompileContext, CompiledEnclosure, PlateMount, closure_joint, cnc_body_contours, connected_pad,
    difference, inset_windows, intersection, outer_rings, profile_overlay,
    reserve_fastener_material, solid_contour,
};
use crate::geometry::BooleanOverlayRule;
use crate::geometry2d::inside_outline;
use crate::mechanical::clearance::overlaps_pcb;
use crate::mechanical::dfm;
use crate::mechanical::keepouts::edge_distance;
use crate::mechanical::placement;
use crate::mechanical::types::expanded_outline;
use crate::model::*;

/// Net signed area of a contour set (solids positive, holes negative).
pub(super) fn contours_area(contours: &[Contour]) -> f64 {
    contours
        .iter()
        .map(|ring| {
            let area = polygon_signed_area(&ring.points).abs();
            if ring.hole { -area } else { area }
        })
        .sum()
}

/// Outcome of resolving a requested bezel overhang against the cavity.
pub(super) struct OverhangInset {
    /// Window rings after the effective inset.
    pub(super) inset: Vec<Contour>,
    /// Inset actually applied; below the request when the requested inset
    /// would leave no opening at all.
    pub(super) effective: f64,
    /// Smallest overhang at which the keycap clearance already contains the
    /// whole inset, so larger values change nothing. Present only when the
    /// requested (unclamped) value reached that point.
    pub(super) saturated_at: Option<f64>,
}

/// Apply a bezel overhang, clamping it to the largest inset that still leaves
/// an opening instead of silently dropping the overhang when the requested
/// inset collapses every ring, and report where keycap clearance saturates it.
pub(super) fn overhang_inset(
    window_base: &[Contour],
    keycap_clearance: &[Contour],
    requested: f64,
) -> Result<OverhangInset, String> {
    const TOLERANCE: f64 = 0.05;
    let try_inset = |amount: f64| inset_windows(window_base, amount, "top-bezel-overhang");
    let (inset, effective) = match try_inset(requested) {
        Ok(inset) => (inset, requested),
        Err(_) => {
            // Erosion is monotone: any smaller inset that works is a floor.
            let (mut lo, mut hi) = (0.0, requested);
            let mut best = try_inset(0.0)?;
            while hi - lo > TOLERANCE {
                let mid = (lo + hi) / 2.0;
                match try_inset(mid) {
                    Ok(candidate) => {
                        best = candidate;
                        lo = mid;
                    }
                    Err(_) => hi = mid,
                }
            }
            (best, lo)
        }
    };
    let subset = |candidate: &[Contour]| -> Result<bool, String> {
        Ok(contours_area(&difference(candidate, keycap_clearance)?) <= 0.01)
    };
    let mut saturated_at = None;
    if effective >= requested && subset(&inset)? {
        // Erosion is nested, so containment is monotone in the amount.
        let (mut lo, mut hi) = (0.0, requested);
        while hi - lo > TOLERANCE {
            let mid = (lo + hi) / 2.0;
            match try_inset(mid) {
                Ok(candidate) if subset(&candidate)? => hi = mid,
                _ => lo = mid,
            }
        }
        saturated_at = Some(hi);
    }
    Ok(OverhangInset {
        inset,
        effective,
        saturated_at,
    })
}

/// Check the whole fastener footprint against the profile without building a
/// throwaway 16-gon boolean: the disc lies inside exactly when its center is
/// inside and every ring stays at least a radius away.
pub(super) fn profile_contains(contours: &[Contour], at: Vec2, radius: f64) -> bool {
    inside_outline(at, contours)
        && contours
            .iter()
            .all(|ring| edge_distance(&ring.points, at) >= radius)
}

pub(super) fn blocker_windows(
    ctx: &CompileContext<'_>,
    blocker: &BlockerSpec,
    cavity: &[Contour],
) -> Result<Vec<Contour>, String> {
    super::super::shared::blocker_windows(ctx.document, ctx.config, blocker, cavity)
}

pub(super) fn tabbed_plate(
    core: &[Contour],
    cavity: &[Contour],
    mounts: &[Mount],
    config: &MechanicalConfiguration,
) -> Result<Vec<Contour>, String> {
    let edges = outer_rings(core);
    let mut plate = core.to_vec();
    for mount in mounts.iter().filter(|m| !inside_outline(m.at, &edges)) {
        let points = connected_pad(mount.at, mounts::boss_diameter(config, mount) / 2.0, &edges);
        plate = profile_overlay(&plate, &[solid_contour(points)], BooleanOverlayRule::Union)?;
    }
    // A tab bridge can enter the plate core but must preserve its apertures.
    difference(&intersection(&plate, cavity)?, &cutout_windows(core))
}

pub(super) fn cutout_windows(plate: &[Contour]) -> Vec<Contour> {
    plate
        .iter()
        .filter(|ring| ring.hole)
        .map(|ring| solid_contour(ring.points.clone()))
        .collect()
}

pub(super) type RimCavity = (Vec<Contour>, Vec<Contour>, Vec<Contour>, Option<f64>);
pub(super) type ClosureSet = (Vec<Mount>, Vec<Contour>);

pub(super) fn rim_and_cavity(
    ctx: &CompileContext<'_>,
    mode: PlateMount,
    wall: f64,
    wall_height: f64,
    out: &mut CompiledEnclosure,
) -> Result<RimCavity, (&'static str, String)> {
    let config = ctx.config;
    let revision = ctx.document.revision;
    let tabbed = matches!(mode, PlateMount::Top | PlateMount::Bottom);
    let precise = precise_mode(mode);
    let frame = outer_rings(ctx.frame_contours);
    let rim = if precise {
        // Earlier generic closure proposals may have enlarged the frame. Size
        // the precision rim once from the PCB, then reserve separate fastener lands.
        expanded_outline(
            &outer_rings(ctx.contours),
            wall + config.clearance,
            revision,
        )
        .map_err(geometry_error)?
    } else if wall > config.wall_thickness {
        expanded_outline(&frame, wall - config.wall_thickness, revision).map_err(geometry_error)?
    } else {
        frame
    };
    let radius = dfm::cavity_corner_radius(config, "bottom", wall_height);
    let rim = cnc_body_contours(config, revision, rim, radius, out);
    let core = inset_windows(&rim, wall, "top-case").map_err(geometry_error)?;
    // Leave enough radial room for an entire receiver and its edge clearance
    // beyond the switch plate, without reusing the exterior as the plate outline.
    let closure_diameter = mounts::M2_CLEARANCE + 2.0 * placement::radial_wall(config);
    let plate_mount_diameter =
        mounts::default_plate_mount_diameter(config, mode, mounts::M2_CLEARANCE);
    let fastener_band =
        closure_diameter.max(plate_mount_diameter) + 2.0 * config.clearance.max(0.4);
    let extra_rim = if tabbed {
        fastener_band + config.clearance.max(0.4)
    } else if mode == PlateMount::Integrated {
        (fastener_band + config.clearance.max(0.4) - wall).max(0.0)
    } else {
        0.0
    };
    let outer = if extra_rim > 0.0 {
        expanded_outline(&rim, extra_rim, revision).map_err(geometry_error)?
    } else {
        rim
    };
    let cavity = if tabbed {
        inset_windows(&outer, wall, "top-case").map_err(geometry_error)?
    } else {
        core.clone()
    };
    // The lower skirt and every bezel boolean start on the same grid, even
    // when no closure pad was cut into the cavity.
    let cavity = difference(&cavity, &[]).map_err(geometry_error)?;
    Ok((outer, core, cavity, radius))
}

pub(super) fn geometry_error(message: String) -> (&'static str, String) {
    ("two-piece-profile", message)
}

pub(super) fn precise_mode(mode: PlateMount) -> bool {
    matches!(
        mode,
        PlateMount::Top | PlateMount::Bottom | PlateMount::Integrated
    )
}

pub(super) fn require_land<M: Into<String>>(
    ok: bool,
    id: &'static str,
    message: impl FnOnce() -> M,
) -> Result<(), (&'static str, String)> {
    if ok {
        Ok(())
    } else {
        Err((id, message().into()))
    }
}

pub(super) fn closures_and_joints(
    ctx: &CompileContext<'_>,
    out: &mut CompiledEnclosure,
    mode: PlateMount,
    core: &[Contour],
    outer: &[Contour],
    cavity: &mut Vec<Contour>,
    (seam, top_z, closure_depth): (f64, f64, f64),
) -> Result<ClosureSet, (&'static str, String)> {
    let d = ctx.datums;
    let config = ctx.config;
    let wall_height = (seam - d.floor_z).max(0.0);
    let precise = precise_mode(mode);
    let authored = ctx.document.mechanical.as_ref().unwrap_or(config);
    let closure_anchors = if precise {
        authored.effective_closure_mounts_for(&config.architecture)
    } else {
        config.effective_closure_mounts()
    };
    let protected = if precise {
        profile_overlay(core, &outer_rings(ctx.contours), BooleanOverlayRule::Union)
            .map_err(geometry_error)?
    } else {
        Vec::new()
    };
    let closure_diameter = mounts::M2_CLEARANCE + 2.0 * placement::radial_wall(config);
    let mut closures = match &closure_anchors {
        Some(anchors) => anchors
            .iter()
            .map(|closure| closure.mount.clone())
            .collect(),
        None if precise => mounts::outboard_mounts(
            ctx,
            outer,
            &protected,
            placement::MOUNT_PROPOSAL_PREFIX,
            closure_diameter / 2.0,
            (d.bottom_z, top_z),
        )
        .map_err(geometry_error)?,
        None => placement::closures(config, ctx.contours, outer, ctx.keepouts, wall_height),
    };
    let bezel_margin = match &config.architecture {
        EnclosureArchitecture::TopMount { two_piece }
        | EnclosureArchitecture::BottomMount { two_piece }
        | EnclosureArchitecture::IntegratedPlate { two_piece } => {
            config.wall_thickness.max(two_piece.bezel_margin)
        }
        EnclosureArchitecture::TwoPiece { spec } => config.wall_thickness.max(spec.bezel_margin),
        _ => config.wall_thickness,
    };
    require_land(
        !precise || closure_anchors.is_some() || !closures.is_empty(),
        "closure-land",
        || {
            format!(
                "No outboard shell closure sites fit around the plate and PCB (each screw needs {:.2} mm radial land with {:.2} mm clearance; current housing margin is {:.2} mm). Increase Bezel margin / Wall thickness in Construction or Dimensions.",
                closure_diameter / 2.0,
                config.clearance,
                bezel_margin
            )
        },
    )?;
    for mount in closures.iter_mut() {
        if precise {
            let diameter = mounts::boss_diameter(config, mount);
            let envelope = diameter + 2.0 * config.clearance;
            let hits_plate = overlaps_pcb(mount.at, envelope, &protected);
            let inside_outer = profile_contains(outer, mount.at, envelope / 2.0);
            require_land(!hits_plate && inside_outer, "closure-land", || {
                let reason = match (hits_plate, inside_outer) {
                    (true, false) => {
                        "overlaps the plate/PCB and extends past the outer housing wall"
                    }
                    (true, true) => "overlaps the plate or PCB clearance zone",
                    (false, false) => "extends outside the outer housing bezel wall",
                    (false, true) => "lacks required outboard clearance",
                };
                format!(
                    "Shell closure '{}' at ({:.1}, {:.1} mm) requires an outboard land clear of the plate and PCB ({reason}; needs {:.2} mm envelope vs {:.2} mm margin). Move or remove it in Closure screws, or increase Bezel margin.",
                    mount.id, mount.at.x, mount.at.y, envelope, bezel_margin
                )
            })?;
            mount.boss_diameter = Some(diameter);
            // The closure column runs from the exterior bottom up to the blind upper receiver.
            reserve_fastener_material(cavity, mount, dfm::minimum_web(config))
                .map_err(geometry_error)?;
        }
        let mut joint = closure_joint(
            mount,
            d,
            config.clearance,
            "top-case",
            vec!["bottom".into()],
            false,
        );
        joint.z_from = d.bottom_z;
        joint.z_to = if precise { seam + closure_depth } else { top_z };
        joint.boss_diameter = None;
        out.joints.push(joint);
    }
    Ok((closures, protected))
}

pub(super) fn resolve_plate_mounts(
    ctx: &CompileContext<'_>,
    mode: PlateMount,
    cavity: &[Contour],
    window: &mut Vec<Contour>,
    protected: &[Contour],
    top_z: f64,
) -> Result<Vec<Mount>, (&'static str, String)> {
    let d = ctx.datums;
    let config = ctx.config;
    let receiver = if mode == PlateMount::Top {
        "top-case"
    } else {
        "bottom"
    };
    require_land(
        mounts::can_receive_blind_screw(config, receiver)
            && !(mode == PlateMount::Bottom && crate::mechanical::rules::uses_sheet_bottom(config)),
        "blind-receiver",
        || format!("Select a solid process for '{receiver}' to receive blind suspension screws."),
    )?;
    let authored = ctx.document.mechanical.as_ref().unwrap_or(config);
    let plate_mount_diameter =
        mounts::default_plate_mount_diameter(config, mode, mounts::M2_CLEARANCE);
    let mut plate_mounts = if authored.mounts.is_empty() {
        mounts::outboard_mounts(
            ctx,
            cavity,
            protected,
            "plate-mount-",
            plate_mount_diameter / 2.0,
            (d.floor_z, top_z),
        )
        .map_err(geometry_error)?
    } else {
        authored.mounts.clone()
    };
    require_land(
        !plate_mounts.is_empty(),
        "plate-mount-land",
        || "No outboard suspension sites fit next to the plate.",
    )?;
    for mount in &mut plate_mounts {
        let diameter = mount.boss_diameter.unwrap_or_else(|| {
            mounts::default_plate_mount_diameter(config, mode, mount.hole_diameter)
        });
        require_land(
            profile_contains(cavity, mount.at, diameter / 2.0),
            "plate-mount-land",
            || {
                format!(
                    "Suspension mount '{}' needs clearance from the walls and shell closures.",
                    mount.id
                )
            },
        )?;
        mount.boss_diameter = Some(diameter);
        let mut pad = mount.clone();
        if mode == PlateMount::Bottom {
            // Preserve solid bezel stock around the head pocket even when an
            // authored lower receiver is narrower than the screw head.
            let cover = mounts::head_pocket_diameter(mount.hole_diameter) + 2.0;
            pad.boss_diameter = Some(diameter.max(cover));
        }
        reserve_fastener_material(window, &pad, dfm::minimum_web(config))
            .map_err(geometry_error)?;
    }
    Ok(plate_mounts)
}
