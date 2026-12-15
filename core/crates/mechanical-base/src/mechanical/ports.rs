//! Wall cuts for edge-access parts.
//!
//! Port geometry resolves from each definition's declarative `port_interfaces`
//! first, so custom and imported parts get automatic case openings without
//! hardcoded entries here; generator-backed definitions that predate the
//! metadata keep the legacy source table below. Openings that straddle the
//! parting seam of a multi-body enclosure split across the straddled bodies.
//!
//! USB-C cable corridors sweep the receptacle datum plus the
//! [`CableAccessSpec`] overmold from the resolved mounting plane.

pub mod access;

use super::datums::{body_z_span, enclosure_wall_top};
use super::dfm::minimum_web;
use super::keepouts::{Band, KeepoutKind, KeepoutMap};
use super::types::push_subtract_prism;
use crate::geometry2d::{add, distance, points_bounds, scale, sub};
use crate::model::*;
use boardstudio_contracts::polygon_contains;
use std::borrow::Cow;
use std::collections::HashMap;

const MAX_REACH: f64 = 18.0;
pub const THROUGH_WALL: f64 = 0.05;

/// Oriented aperture rectangle `[inner-left, outer-left, outer-right, inner-right]`
/// shared by board ports, display relief, and fixed daughterboard bays.
///
/// `at` is the world anchor, `out` the world unit exit direction, `half_width`
/// the swept half-width, `inner_depth` the distance behind `at` (toward `-out`)
/// and `outer_depth` the distance ahead (toward `+out`). Board ports use
/// `THROUGH_WALL` inside and `reach + THROUGH_WALL` outside; display relief
/// uses 1 mm inside and the overmold seating offset outside; fixed bays use
/// the same depths as board ports. Floating-point order matches the original
/// board-port closure (`add`/`sub`/`scale`), pinned by the 37-degree tests.
pub fn oriented_rectangle(
    at: Vec2,
    out: Vec2,
    half_width: f64,
    inner_depth: f64,
    outer_depth: f64,
) -> Vec<Vec2> {
    let lateral = Vec2 {
        x: -out.y,
        y: out.x,
    };
    let offset = scale(lateral, half_width);
    let start = sub(at, scale(out, inner_depth));
    let end = add(at, scale(out, outer_depth));
    vec![
        sub(start, offset),
        sub(end, offset),
        add(end, offset),
        add(start, offset),
    ]
}

/// World datum for one board-mounted port: `(anchor, exit, lateral)`.
///
/// `local_at` must already carry live generator flags (see `interface_spec`
/// via kernel `live_anchor`); `local_out` must already be normalized for the
/// board-port path (see `validate_interface`). The exit derives as
/// `world(at+out) - world(at)` so translation cancels exactly as the original
/// board-port path did; callers over unnormalized custom inputs (display
/// relief) normalize after. Pinned bit-exact at 37 degrees.
///
/// Kernel `datum_world` is deliberately not reused here: it rotates the exit
/// directly, while this path differences two translated transforms, and the
/// two orders differ in the last bit on persisted poses.
pub fn board_port_datum(
    pose: &Pose2,
    side: Side,
    local_at: Vec2,
    local_out: Vec2,
) -> (Vec2, Vec2, Vec2) {
    let at = crate::geometry::part_to_world(local_at, pose, side.clone());
    let tip = crate::geometry::part_to_world(add(local_at, local_out), pose, side);
    let out = sub(tip, at);
    let lateral = Vec2 {
        x: -out.y,
        y: out.x,
    };
    (at, out, lateral)
}

/// Swept aperture for one moving board mount: `(width, bottom_world, top_world)`.
///
/// Wraps [`access::swept_aperture`] with the board-port inputs (moving gasket
/// travel, fit pad, mounting-face side, seating-plane base) so board ports,
/// display relief, and the Case inspector agree. Fixed bays keep zero travel
/// via [`access::swept_aperture`] directly (see `daughterboard.rs`).
pub fn swept_aperture_for_mount(
    receptacle_width: f64,
    receptacle_bottom: f64,
    receptacle_height: f64,
    cable: Option<CableAccessSpec>,
    mount: &super::part_mount::ResolvedPartMount,
    config: &MechanicalConfiguration,
) -> (f64, f64, f64) {
    // Board parts ride the moving PCB/plate stack, so gasket travel applies
    // exactly once via the shared sweep; fixed case-mounted daughterboards
    // bypass this helper (see `daughterboard.rs`, zero travel explicitly).
    let travel = super::datums::port_vertical_travel(config, false);
    let pad = access::fit_pad(config.clearance, travel);
    let is_underside = mount.mounting_face() == Band::PcbBottom;
    let base_z = mount.seating_plane_z();
    access::swept_aperture(
        receptacle_width,
        receptacle_bottom,
        receptacle_height,
        cable,
        pad,
        travel,
        is_underside,
        base_z,
    )
}

/// Swept USB Z span for the Case inspector: `(width, bottom, top)` in world Z,
/// or `None` when the mount carries no USB interface.
///
/// Replaces Case's second interface lookup + sweep setup with the compiler's
/// exact inputs (merged declared-or-registry interface by the mount's USB id,
/// effective cable, moving travel). Preserves the mount's `None` when no USB.
pub fn swept_usb_span_for_mount(
    config: &MechanicalConfiguration,
    part: &Part,
    definition: &PartDefinition,
    mount: &super::part_mount::ResolvedPartMount,
) -> Option<(f64, f64, f64)> {
    let id = mount.usb_interface_id()?;
    // Merged port interfaces for one placement: authored definition list wins,
    // else the generator registry fallback (mirrors `part_mount`'s merge).
    let interface = if !definition.port_interfaces.is_empty() {
        definition
            .port_interfaces
            .iter()
            .find(|interface| interface.id == id)?
            .clone()
    } else {
        registry_port_interfaces(part, definition)
            .into_iter()
            .find(|interface| interface.id == id)?
    };
    let cable = access::effective_cable_access(&interface, definition);
    Some(swept_aperture_for_mount(
        interface.width,
        interface.z_bottom,
        interface.height,
        cable,
        mount,
        config,
    ))
}

fn source(definition: &PartDefinition) -> Option<&str> {
    definition
        .generator
        .as_ref()?
        .source
        .strip_prefix("ceoloide/")
}

pub fn is_controller(definition: &PartDefinition) -> bool {
    matches!(
        source(definition),
        Some("mcu_nice_nano" | "mcu_promicro" | "mcu_supermini_nrf52840")
    )
}

struct PortSpec<'a> {
    label: Cow<'a, str>,
    at: Vec2,
    out: Vec2,
    width: f64,
    bottom: f64,
    height: f64,
    corner_radius: f64,
    max_reach: f64,
    cable: Option<CableAccessSpec>,
}

fn validate_interface(interface: &PortInterface) -> Result<Vec2, &'static str> {
    if ![
        interface.at.x,
        interface.at.y,
        interface.out.x,
        interface.out.y,
        interface.width,
        interface.z_bottom,
        interface.height,
        interface.corner_radius,
    ]
    .iter()
    .all(|v| v.is_finite())
        || interface.width <= 0.0
        || interface.height <= 0.0
        || interface.corner_radius < 0.0
        || interface
            .max_reach
            .is_some_and(|reach| !reach.is_finite() || reach <= 0.0)
    {
        return Err("the declared port interface has non-finite or non-positive dimensions.");
    }
    if let Some(access) = interface.cable_access {
        access.validate().map_err(|_| "the declared cable dimensions are invalid or the overmold cannot cover the plug nose.")?;
    }
    let len = interface.out.x.hypot(interface.out.y);
    if !len.is_finite() || len <= 1e-9 {
        return Err("the declared port interface has a zero-length outward direction.");
    }
    Ok(Vec2 {
        x: interface.out.x / len,
        y: interface.out.y / len,
    })
}

fn specs<'a>(
    part: &Part,
    definition: &'a PartDefinition,
) -> Vec<Result<PortSpec<'a>, &'static str>> {
    if !definition.port_interfaces.is_empty() {
        return definition
            .port_interfaces
            .iter()
            .map(|interface| {
                let out = validate_interface(interface)?;
                Ok(interface_spec(
                    part,
                    definition,
                    interface,
                    Cow::Borrowed(interface.label.as_str()),
                    out,
                ))
            })
            .collect();
    }
    registry_port_interfaces(part, definition)
        .into_iter()
        .map(|mut interface| {
            let out = validate_interface(&interface)?;
            let label = Cow::Owned(std::mem::take(&mut interface.label));
            Ok(interface_spec(part, definition, &interface, label, out))
        })
        .collect()
}

#[cfg(test)]
fn spec<'a>(part: &Part, definition: &'a PartDefinition) -> Option<PortSpec<'a>> {
    specs(part, definition).into_iter().find_map(Result::ok)
}

/// A declared interface, with live generator flags applied and normalized `out`.
///
/// The catalogue computes `port_interfaces` at default parameters, but the
/// part's merged parameters can shift the physical connector: the staggered
/// reversible TRRS layout moves the barrel by half a pin pitch, so the live
/// flags win here exactly as they do in the footprint renderer.
fn interface_spec<'a>(
    part: &Part,
    definition: &PartDefinition,
    interface: &PortInterface,
    label: Cow<'a, str>,
    out: Vec2,
) -> PortSpec<'a> {
    PortSpec {
        label,
        at: boardstudio_core_kernel::ports::live_anchor(part, definition, interface),
        out,
        width: interface.width,
        bottom: interface.z_bottom,
        height: interface.height,
        corner_radius: interface.corner_radius,
        max_reach: interface.max_reach.unwrap_or(MAX_REACH),
        cable: access::effective_cable_access(interface, definition),
    }
}

/// Registry fallback for saved definitions that predate `port_interfaces`.
pub fn registry_port_interfaces(part: &Part, definition: &PartDefinition) -> Vec<PortInterface> {
    boardstudio_core_kernel::ports::registry_interfaces(part, definition)
}

/// Supported access interfaces on this board, including disabled or currently
/// obstructed candidates so the user can control the same part across edits.
pub fn auto_port_candidates<'a>(
    document: &'a ProjectDoc,
    board_id: &str,
) -> impl Iterator<Item = (&'a Part, Cow<'a, str>)> + use<'a> {
    port_parts(document, board_id).filter_map(|(part, _, spec)| Some((part, spec.ok()?.label)))
}

/// Board parts whose socket standoff and vertical stacking the Case inspector
/// edits: socketed controllers, parts carrying top-face interfaces (displays,
/// top-actuated switches) and parts that already carry socket/stack mounting
/// so existing values stay editable.
pub fn part_mounting_candidates<'a>(
    document: &'a ProjectDoc,
    board_id: &str,
) -> impl Iterator<Item = (&'a Part, &'a PartDefinition)> + use<'a> {
    let board = document.boards.iter().find(|board| board.id == board_id);
    document
        .parts
        .iter()
        .filter(move |part| {
            board.is_some_and(|board| board.part_ids.contains(&part.id))
                && !super::clearance::is_mirrored_part_id(&part.id)
        })
        .filter_map(|part| {
            let definition = document
                .definitions
                .iter()
                .find(|definition| definition.id == part.definition_id)?;
            (is_controller(definition)
                || !super::clearance::resolve_top_interfaces(part, definition).is_empty()
                || part.socket_kind().is_some()
                || part.stacked_on().is_some())
            .then_some((part, definition))
        })
}

fn port_parts<'a>(
    document: &'a ProjectDoc,
    board_id: &str,
) -> impl Iterator<
    Item = (
        &'a Part,
        &'a PartDefinition,
        Result<PortSpec<'a>, &'static str>,
    ),
> + use<'a> {
    let board = document.boards.iter().find(|board| board.id == board_id);
    document.parts.iter().flat_map(move |part| {
        if !board.is_some_and(|board| board.part_ids.contains(&part.id)) {
            return Vec::new();
        }
        let Some(definition) = document
            .definitions
            .iter()
            .find(|def| def.id == part.definition_id)
        else {
            return Vec::new();
        };
        specs(part, definition)
            .into_iter()
            .map(move |spec| (part, definition, spec))
            .collect()
    })
}

fn ray_exit(at: Vec2, out: Vec2, ring: &Contour, max_reach: f64) -> Option<f64> {
    let cross = |a: Vec2, b: Vec2| a.x * b.y - a.y * b.x;
    ring.points
        .iter()
        .zip(ring.points.iter().cycle().skip(1))
        .filter_map(|(&start, &end)| {
            let edge = sub(end, start);
            let divisor = cross(out, edge);
            if divisor.abs() < 1e-9 {
                return None;
            }
            let relative = sub(start, at);
            let reach = cross(relative, edge) / divisor;
            let fraction = cross(relative, out) / divisor;
            (reach > 0.0 && reach <= max_reach && (0.0..=1.0).contains(&fraction)).then_some(reach)
        })
        .min_by(f64::total_cmp)
}

fn wall_reach(anchors: [Vec2; 3], out: Vec2, wall: &[Contour], max_reach: f64) -> Option<f64> {
    let ring = wall.iter().find(|ring| {
        !ring.hole
            && anchors
                .iter()
                .all(|&point| polygon_contains(&ring.points, point))
    })?;
    anchors.into_iter().try_fold(0.0_f64, |max, anchor| {
        Some(max.max(ray_exit(anchor, out, ring, max_reach)?))
    })
}

#[derive(Clone, Debug)]
pub struct AutoPort {
    pub part_id: String,
    pub max_reach: f64,
    pub corner_radius: f64,
    pub opening: CaseOpening,
    /// Effective USB cable spec when this port sweeps an overmold corridor;
    /// `None` preserves legacy receptacle-only geometry for TRRS, switches,
    /// and custom non-USB ports.
    pub cable: Option<CableAccessSpec>,
}

fn skipped(part_id: &str, reason: &str) -> Finding {
    super::types::case_finding(
        format!("mechanical:auto-port-skipped:{part_id}"),
        Severity::Warning,
        format!("Automatic port opening was skipped: {reason}"),
        vec![part_id.into()],
    )
}

fn unreachable_wall_message(max_reach: f64) -> String {
    if max_reach == MAX_REACH {
        "the connector cannot reach the perimeter wall within 18 mm.".into()
    } else {
        format!("the connector cannot reach the perimeter wall within {max_reach} mm.")
    }
}

fn finished_wall_message(max_reach: f64) -> String {
    if max_reach == MAX_REACH {
        "the finished perimeter wall is beyond the 18 mm access reach.".into()
    } else {
        format!("the finished perimeter wall is beyond the {max_reach} mm access reach.")
    }
}

pub fn openings(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    wall: &[Contour],
    floor: &mut f64,
    map: &mut KeepoutMap,
    findings: &mut Vec<Finding>,
) -> Vec<AutoPort> {
    let mut openings = Vec::new();
    let (integrated, sheet_bottom, middle_frame) = super::rules::rigid_flags(config);
    let open_sides = sheet_bottom && !integrated && !middle_frame;
    let definitions: HashMap<_, _> = document
        .definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    for (part, definition, spec_result) in port_parts(document, &config.board_id) {
        if config.disabled_auto_ports.contains(&part.id) {
            continue;
        }
        let mut skip = |reason| findings.push(skipped(&part.id, reason));
        let spec = match spec_result {
            Ok(spec) => spec,
            Err(reason) => {
                skip(reason);
                continue;
            }
        };
        if open_sides {
            skip("the sheet bottom has no perimeter wall.");
            continue;
        }
        let part = crate::matrix::layout::evaluated_part(document, part);
        let (at, out, lateral) =
            board_port_datum(&part.pose, part.side.clone(), spec.at, spec.out);
        // The geometry pass reports invalid stacks and contact layouts.
        let Ok(mount) = super::part_mount::resolve_part_mount(
            document,
            &config.board_id,
            &part,
            definition,
            &definitions,
            config.pcb_thickness,
        ) else {
            continue;
        };
        // One shared sweep: receptacle + fit allowance union finished USB
        // overmold (no duplicate pad), travel once, underside mirrored.
        let (swept_width, swept_bottom, swept_top) = swept_aperture_for_mount(
            spec.width,
            spec.bottom,
            spec.height,
            spec.cable,
            &mount,
            config,
        );
        let half_width = swept_width / 2.0;
        // Check both jambs as well as the center, so an oblique cut actually
        // crosses the wall for its full width, even on a chamfered outline.
        let anchors = [-half_width, 0., half_width].map(|shift| add(at, scale(lateral, shift)));
        let Some(reach) = wall_reach(anchors, out, wall, spec.max_reach) else {
            skip(&unreachable_wall_message(spec.max_reach));
            continue;
        };
        // Blocking recess: a wall deeper than `max_recess_mm` cannot seat the boot.
        if let Some(cable) = spec.cable
            && let Some(blocked) = access::check_recess(&part.id, reach, cable)
        {
            findings.push(blocked);
            continue;
        }
        // Finished shells are built after placement (precision rims, overlap
        // shrouds, tongues, bezels), so the fitted corridor can run past the
        // frame wall. Reserve the full bounded continuation plus web so
        // automatic mounts outside the frame avoid the real swept corridor; the
        // fitted recess check still blocks walls the boot cannot cross.
        let reserved_reach = spec.max_reach;
        let (bottom, top) = (swept_bottom, swept_top);
        let wall_top = enclosure_wall_top(config);
        if bottom >= wall_top {
            skip("the access opening is above the perimeter wall.");
            continue;
        }
        let points = oriented_rectangle(at, out, half_width, THROUGH_WALL, reach + THROUGH_WALL);
        let swept = oriented_rectangle(
            at,
            out,
            half_width,
            THROUGH_WALL,
            reserved_reach + THROUGH_WALL,
        );
        let bounds = points_bounds(&swept);
        if map.entries().iter().any(|obstacle| {
            obstacle.intersects_z_range(bottom, top)
                && obstacle.owner != part.id
                && obstacle.kind != KeepoutKind::KeycapEnvelope
                && obstacle.kind != KeepoutKind::BatteryAndCable
                && obstacle.overlaps(&swept, bounds)
        }) {
            // A real USB obstruction blocks (the boot cannot seat); non-USB
            // keeps the legacy skip warning.
            if spec.cable.is_some() {
                findings.push(access::obstruction_blocked_finding(&part.id));
            } else {
                skip("a switch or component obstructs the access path.");
            }
            continue;
        }
        // A connector mounted under the PCB may set the enclosure depth.
        // Keep the cut entirely above the structural bottom skin.
        let candidate_floor = floor.min(bottom);
        let min_floor =
            super::dfm::bottom_rules(config).map_or(0.8, |rules| rules.min_pocket_floor.0);
        let z = bottom.max(
            candidate_floor - config.bottom_thickness + min_floor.max(config.bottom_thickness),
        );
        if top <= z {
            skip("the access opening would cut into the required floor thickness.");
            continue;
        }
        *floor = candidate_floor;
        let max_corner = ((top - z) / 2.0).min(half_width);
        // Cable corridors cut rectangular prisms (plan B2): rounding the
        // plan-view corridor would pinch the plug entry. Non-USB keeps it.
        let corner_radius = if spec.cable.is_some() {
            0.0
        } else {
            spec.corner_radius.min(max_corner).max(0.0)
        };
        openings.push(AutoPort {
            part_id: part.id.clone(),
            max_reach: spec.max_reach,
            corner_radius,
            opening: CaseOpening {
                points,
                z,
                height: top - z,
            },
            cable: spec.cable,
        });
        map.add_with_z(
            &part.id,
            KeepoutKind::PortAccessCorridor,
            oriented_rectangle(
                at,
                out,
                half_width + minimum_web(config),
                THROUGH_WALL,
                reserved_reach + THROUGH_WALL,
            ),
            (z, top),
        );
    }
    openings
}

/// USB-C access interface for a modular daughterboard bay.
///
/// Unified C3/S1/C5 bays and custom bays share the interchangeable USB-C
/// insert envelope: a 12.0 x 6.5 mm receptacle datum with a 1.5 mm corner radius,
/// centered on the daughterboard's rear edge (+Y) at the bay offset. The
/// anchor sits flush with the bay mounting surface; the bay compiler offsets
/// it by the bay Z when it resolves the opening against the case walls.
///
/// The bay is a fixed case mount (zero gasket travel), but the corridor still
/// sweeps the practical overmold default so a booted cable seats.
// Wave 5C's attachment compiler is the first caller; unit tests pin it now.
pub fn daughterboard_port_interface(spec: &DaughterboardSpec) -> PortInterface {
    // The USB-C connector envelope is identical across unified presets and
    // custom bays; the match keeps preset support explicit so a future preset
    // with measured stack differences lands here.
    match spec.preset {
        DaughterboardPreset::UnifiedC3
        | DaughterboardPreset::UnifiedS1
        | DaughterboardPreset::UnifiedC5
        | DaughterboardPreset::Custom => PortInterface {
            id: format!("{}:usb-c", spec.id),
            label: "USB-C".into(),
            at: Vec2 {
                x: spec.offset.x,
                y: spec.offset.y + spec.depth / 2.0,
            },
            out: Vec2 { x: 0.0, y: 1.0 },
            width: 12.0,
            z_bottom: 0.0,
            height: 6.5,
            corner_radius: 1.5,
            max_reach: None,
            cable_access: Some(CableAccessSpec::usb_c_default()),
        },
    }
}

pub fn is_walled_enclosure_body(body: &CaseIR) -> bool {
    matches!(
        body.body.role,
        BodyRole::BottomCase | BodyRole::TopCase | BodyRole::MidLayer
    ) || body.body.is_lid_shell()
}

fn corridor_anchors(points: &[Vec2]) -> Option<(Vec2, [Vec2; 3])> {
    let [start, end, _, other_start] = points else {
        return None;
    };
    let length = distance(*start, *end);
    if !length.is_finite() || length <= 1e-9 {
        return None;
    }
    let out = scale(sub(*end, *start), 1.0 / length);
    let first = add(*start, scale(out, THROUGH_WALL));
    let last = add(*other_start, scale(out, THROUGH_WALL));
    let mid = scale(add(first, last), 0.5);
    Some((out, [first, mid, last]))
}

/// Pre-cut straddle hit: `(body index, overlap_lo, overlap_hi, wall reach)`,
/// retained from the single intersection traversal so the recess check and
/// split stage never recompute wall reach. Post-cut validators recompute fresh
/// via [`straddled_bodies`] (which drops the reach) and never trust these.
type StraddledHit = (usize, f64, f64, f64);

/// Fits a 4-point opening polygon to a retained wall `reach`: moves only the
/// outer edge (`points[1]`, `points[2]`) outward from the jamb midpoints, using
/// the pre-cut `out`/`anchors` so per-body fitting never recomputes wall reach.
fn fit_points_to_reach(points: &mut [Vec2], out: Vec2, anchors: [Vec2; 3], reach: f64) {
    let through = scale(out, reach + THROUGH_WALL);
    points[1] = add(anchors[0], through);
    points[2] = add(anchors[2], through);
}

/// Walled enclosure bodies straddled by `port`, with their exact Z overlaps.
///
/// A body straddles the port when its role is `BottomCase`/`TopCase`/`MidLayer`
/// (or a lid shell), the port's Z span overlaps the body's span, and the port
/// corridor crosses the body's outer wall within `max_reach`. USB cable ports
/// (`cable.is_some()`) additionally straddle `SidePanel` attachments so booted
/// cables cut modular side walls; TRRS, switches, and custom non-USB keep the
/// legacy walled-only set. Returns body indices with their exact
/// `[overlap_lo, overlap_hi]`.
pub fn straddled_bodies(bodies: &[CaseIR], port: &AutoPort) -> Vec<(usize, f64, f64)> {
    straddled_bodies_with_reach(bodies, port)
        .into_iter()
        .map(|(index, lo, hi, _)| (index, lo, hi))
        .collect()
}

/// Pre-cut straddle set with retained wall reaches (see [`StraddledHit`]).
fn straddled_bodies_with_reach(bodies: &[CaseIR], port: &AutoPort) -> Vec<StraddledHit> {
    intersected_bands(bodies, port, |body| {
        is_walled_enclosure_body(body)
            || (body.body.role == BodyRole::SidePanel && port.cable.is_some())
    })
}

fn intersected_bands(
    bodies: &[CaseIR],
    port: &AutoPort,
    eligible: impl Fn(&CaseIR) -> bool,
) -> Vec<StraddledHit> {
    let opening = &port.opening;
    if !opening.z.is_finite() || !opening.height.is_finite() || opening.height <= 0.0 {
        return Vec::new();
    }
    let Some((out, anchors)) = corridor_anchors(&opening.points) else {
        return Vec::new();
    };
    let top = opening.z + opening.height;
    bodies
        .iter()
        .enumerate()
        .filter_map(|(index, body)| {
            if !eligible(body) {
                return None;
            }
            let (body_lo, body_hi) = body_z_span(body)?;
            let overlap_lo = opening.z.max(body_lo);
            let overlap_hi = top.min(body_hi);
            if overlap_hi <= overlap_lo {
                return None;
            }
            let reach = wall_reach(anchors, out, &body.contours, port.max_reach)?;
            Some((index, overlap_lo, overlap_hi, reach))
        })
        .collect()
}

/// Whether `body` already carries `ring` over `[z_min, z_max]` as a port cut,
/// so a repeated pass never double-cuts the same prism.
fn has_identical_port_cut(body: &CaseBody, ring: &ExactRing, z_min: f64, z_max: f64) -> bool {
    body.ops.iter().any(|op| match op {
        BodyOp::SubtractPrism {
            ring: existing,
            z_min: lo,
            z_max: hi,
            semantic: Some(FeatureSemantic::PortCutout),
            ..
        } => existing == ring && (*lo - z_min).abs() <= 1e-9 && (*hi - z_max).abs() <= 1e-9,
        _ => false,
    })
}

/// Cut one fitted port prism on `body`, skipping the push when the identical
/// cut already exists.
fn push_port_cut(body: &mut CaseBody, ring: ExactRing, z_min: f64, z_max: f64) {
    if has_identical_port_cut(body, &ring, z_min, z_max) {
        return;
    }
    push_subtract_prism(
        body,
        "port",
        ring,
        z_min,
        z_max,
        Some(FeatureSemantic::PortCutout),
    );
}

/// Split a port opening across every enclosure body its Z span straddles.
///
/// When a port's Z span crosses the parting seam between two or more walled
/// enclosure bodies, each straddled body receives its exact Z-clipped, wall-fitted
/// share tagged `FeatureSemantic::PortCutout`. With `insert`, each housing cutout
/// widens to the interchangeable insert pocket and the pre-allocated
/// `PortInsert` body is settled (see [`emit_port_insert`]).
/// Build an `ExactRing` for a 4-corner port prism, rounding its corners by
/// `corner_radius` when positive and geometrically valid.
fn rounded_opening_ring(points: &[Vec2], corner_radius: f64) -> ExactRing {
    if !corner_radius.is_finite() || corner_radius <= 1e-6 || points.len() != 4 {
        return ExactRing::from_polygon(points);
    }
    let edges: Vec<f64> = (0..4)
        .map(|i| distance(points[i], points[(i + 1) % 4]))
        .collect();
    let min_edge = edges.iter().copied().fold(f64::INFINITY, f64::min);
    let r = corner_radius.min(min_edge * 0.45);
    if r <= 1e-6 {
        return ExactRing::from_polygon(points);
    }
    let mut area2 = 0.0;
    for i in 0..4 {
        let a = points[i];
        let b = points[(i + 1) % 4];
        area2 += a.x * b.y - b.x * a.y;
    }
    let ccw = area2 >= 0.0;
    let mut segments = Vec::with_capacity(8);
    let mut start = None;
    for i in 0..4 {
        let prev = points[(i + 3) % 4];
        let curr = points[i];
        let next = points[(i + 1) % 4];
        let d_in = distance(prev, curr);
        let d_out = distance(curr, next);
        if d_in <= 1e-9 || d_out <= 1e-9 {
            return ExactRing::from_polygon(points);
        }
        let u_in = scale(sub(prev, curr), 1.0 / d_in);
        let u_out = scale(sub(next, curr), 1.0 / d_out);
        let p_in = add(curr, scale(u_in, r));
        let p_out = add(curr, scale(u_out, r));
        let center = add(p_in, scale(u_out, r));
        if start.is_none() {
            start = Some(p_in);
        } else {
            segments.push(RingSegment::Line { end: p_in });
        }
        segments.push(RingSegment::Arc {
            end: p_out,
            center,
            ccw,
        });
    }
    let Some(start) = start else {
        return ExactRing::from_polygon(points);
    };
    segments.push(RingSegment::Line { end: start });
    ExactRing { start, segments }
}

/// Cut one port across every straddled body (single or seam-split): each share
/// snaps to its own faces, widens to the insert pocket when present, settles
/// the plug once, then verifies per-body stock. Single and multi-body share
/// this path so inserts and verification never diverge.
///
/// `straddled` comes from the single pre-cut traversal in `cut_port` so
/// per-body fitting reuses retained reaches instead of recomputing wall
/// intersection.
fn split_port_across_bodies_with_radius(
    bodies: &mut [CaseIR],
    port: &AutoPort,
    straddled: &[StraddledHit],
    insert: Option<&PortInsertSpec>,
    config: &MechanicalConfiguration,
    diagnostics: &mut Vec<Finding>,
) {
    if straddled.is_empty() {
        return;
    }
    let Some((out, anchors)) = corridor_anchors(&port.opening.points) else {
        return;
    };
    // Interrupt the seal through its full thickness to avoid a loose flap.
    // A soft seal alone cannot establish wall reach or support a port insert.
    if port.cable.is_some() {
        let seals = intersected_bands(bodies, port, |ir| {
            ir.body.role == BodyRole::GasketElement
                && (ir.body.id == "gasket:seam" || ir.body.id.starts_with("gasket:seam:"))
        });
        for (index, _, _, reach) in seals {
            let seal = &mut bodies[index];
            if let Some((lo, hi)) = body_z_span(seal) {
                let mut points = port.opening.points.clone();
                fit_points_to_reach(&mut points, out, anchors, reach);
                push_port_cut(&mut seal.body, ExactRing::from_polygon(&points), lo, hi);
            }
        }
    }
    let mut fitted_reference: Option<CaseOpening> = None;
    for &(index, overlap_lo, overlap_hi, reach) in straddled {
        // Independent per-body thin-film elimination: each share snaps to its
        // own faces, so a seam split never leaves a film that the single-body
        // path would have removed (Wave 0 baseline, now inverted).
        let (z, height) = body_z_span(&bodies[index]).map_or(
            (overlap_lo, overlap_hi - overlap_lo),
            |(lo, hi)| {
                snap_span_to_faces(
                    overlap_lo,
                    overlap_hi - overlap_lo,
                    lo,
                    hi,
                    min_pocket_floor(&bodies[index], config),
                )
            },
        );
        let mut opening = CaseOpening {
            points: port.opening.points.clone(),
            z,
            height,
        };
        fit_points_to_reach(&mut opening.points, out, anchors, reach);
        if fitted_reference.is_none() {
            fitted_reference = Some(CaseOpening {
                points: opening.points.clone(),
                z: port.opening.z,
                height: port.opening.height,
            });
        }
        if let Some(insert) = insert.filter(|insert| valid_insert(insert)) {
            widen_to_pocket(&mut opening, insert);
        }
        // Cable corridors stay rectangular (plan B2); rounding would pinch the
        // plug entry. Non-USB keeps its corner radius.
        let ring = if port.cable.is_some() {
            ExactRing::from_polygon(&opening.points)
        } else {
            rounded_opening_ring(&opening.points, port.corner_radius)
        };
        push_port_cut(
            &mut bodies[index].body,
            ring,
            opening.z,
            opening.z + opening.height,
        );
    }
    if let Some(insert) = insert {
        let insert_ref = fitted_reference.as_ref().unwrap_or(&port.opening);
        emit_port_insert(
            bodies,
            &straddled,
            insert_ref,
            insert,
            port.cable.is_some(),
            config,
            diagnostics,
        );
    }
    // Independent stock check per intersected body (XY + own Z share + own floor).
    if let Err(message) = access::verify_corridor_clear(bodies, port, config) {
        diagnostics.push(super::types::case_finding(
            format!("mechanical:port-stock-blocked:{}", port.part_id),
            Severity::Error,
            format!(
                "Port '{}' leaves stock inside its cable corridor after splitting: {message}",
                port.part_id,
            ),
            vec![port.part_id.clone()],
        ));
    }
}

/// Whether an insert spec carries usable pocket dimensions.
fn valid_insert(insert: &PortInsertSpec) -> bool {
    [insert.width, insert.height, insert.depth]
        .iter()
        .all(|&side| side.is_finite() && side > 0.0)
}

/// Widen a housing cutout laterally to fit the interchangeable insert pocket,
/// keeping the port centerline. The Z span stays the body's exact overlap:
/// the insert plug itself crosses the parting seam.
fn widen_to_pocket(opening: &mut CaseOpening, insert: &PortInsertSpec) {
    let [start, end, other_end, other_start] = opening.points.as_mut_slice() else {
        return;
    };
    let inner = scale(add(*start, *other_start), 0.5);
    let outer = scale(add(*end, *other_end), 0.5);
    let half = distance(*start, inner);
    let want = insert.width / 2.0;
    if !half.is_finite() || half <= 1e-9 || want <= half {
        return;
    }
    let grow = want / half;
    *start = add(inner, scale(sub(*start, inner), grow));
    *other_start = add(inner, scale(sub(*other_start, inner), grow));
    *end = add(outer, scale(sub(*end, outer), grow));
    *other_end = add(outer, scale(sub(*other_end, outer), grow));
}

/// `vector` as a unit vector, or `fallback` when it is degenerate.
fn unit_or(vector: Vec2, fallback: Vec2) -> Vec2 {
    let length = distance(Vec2 { x: 0.0, y: 0.0 }, vector);
    if length.is_finite() && length > 1e-9 {
        scale(vector, 1.0 / length)
    } else {
        fallback
    }
}

/// Settle the interchangeable insert plug into its pre-allocated body.
///
/// The attachment compiler allocates the `PortInsert` body shell (identity,
/// kind, process); the split works over a fixed body slice, so the solver
/// only settles the plug footprint and Z span here. The plug fills the full
/// port span so it crosses the parting seam with the pocket, then a
/// through-aperture (the swept cable corridor) is cut across its full depth so
/// a booted cable passes; when the pocket cannot contain the corridor plus DFM
/// walls the plug stays a solid blank and a blocking diagnostic fires.
fn emit_port_insert(
    bodies: &mut [CaseIR],
    straddled: &[StraddledHit],
    port: &CaseOpening,
    insert: &PortInsertSpec,
    is_usb: bool,
    config: &MechanicalConfiguration,
    diagnostics: &mut Vec<Finding>,
) {
    let targets: Vec<String> = straddled
        .iter()
        .map(|&(index, _, _, _)| bodies[index].body.id.clone())
        .collect();
    if !valid_insert(insert) {
        diagnostics.push(super::types::case_finding(
            format!("mechanical:port-insert-invalid:{}", insert.id),
            Severity::Warning,
            format!(
                "Port insert {} has invalid dimensions; the housing pockets keep the exact port width.",
                insert.id
            ),
            targets,
        ));
        return;
    }
    // USB inserts must stand taller than the corridor to keep printable top
    // and bottom bridges; only non-USB oversize warns as a misfit.
    if !is_usb && insert.height > port.height {
        diagnostics.push(super::types::case_finding(
            format!("mechanical:port-insert-misfit:{}", insert.id),
            Severity::Warning,
            format!(
                "Port insert {} is {} mm tall but the port cutout is only {} mm tall.",
                insert.id, insert.height, port.height
            ),
            targets.clone(),
        ));
    }
    let prefixed = format!("port-insert:{}", insert.id);
    let Some(slot) = bodies.iter_mut().find(|body| {
        body.body.role == BodyRole::PortInsert
            && (body.body.id == insert.id || body.body.id == prefixed)
    }) else {
        diagnostics.push(super::types::case_finding(
            format!("mechanical:port-insert-missing:{}", insert.id),
            Severity::Warning,
            format!(
                "Port insert {} has no allocated insert body; the housing pockets were cut without the insert solid.",
                insert.id
            ),
            targets,
        ));
        return;
    };
    let [start, end, other_end, other_start] = port.points.as_slice() else {
        return;
    };
    let lateral = unit_or(sub(*other_start, *start), Vec2 { x: 1.0, y: 0.0 });
    let outward = unit_or(sub(*end, *start), Vec2 { x: 0.0, y: 1.0 });
    let half_width = scale(lateral, insert.width / 2.0);
    let half_depth = scale(outward, insert.depth / 2.0);
    // `end` and `other_end` extend `THROUGH_WALL` past the outer wall face;
    // anchor the insert flush with that outer face, extending `depth` inward.
    let outer_face = sub(
        scale(add(*end, *other_end), 0.5),
        scale(outward, THROUGH_WALL),
    );
    let center = sub(outer_face, half_depth);
    slot.contours = vec![Contour {
        points: vec![
            sub(sub(center, half_width), half_depth),
            add(sub(center, half_depth), half_width),
            add(add(center, half_width), half_depth),
            sub(add(center, half_depth), half_width),
        ],
        hole: false,
    }];
    let z = port.z + (port.height - insert.height) / 2.0;
    slot.body.z = Some(z);
    slot.body.thickness = insert.height;
    // The settled plug is a real solid: carry it as an `Extrude` op so
    // downstream readers never see an empty-ops insert shell.
    if let Some(outer) = slot.contours.first() {
        let id = format!("port-insert:{}:{}", insert.id, slot.body.ops.len());
        slot.body.ops.push(BodyOp::Extrude {
            id,
            outer: ExactRing::from_polygon(&outer.points),
            holes: Vec::new(),
            z_min: z,
            z_max: z + insert.height,
            semantic: None,
        });
    }
    cut_insert_aperture(
        slot,
        port,
        insert,
        is_usb,
        lateral,
        outward,
        center,
        z,
        config,
        targets,
        diagnostics,
    );
}

/// Cut the swept corridor through the settled insert plug as a full-depth slot
/// along the insertion axis (leaving DFM side cheeks, plus top/bottom bridges
/// when the plug stands taller); when the pocket cannot contain the corridor
/// plus walls the plug stays a solid blank and a blocking diagnostic fires.
#[allow(clippy::too_many_arguments)]
fn cut_insert_aperture(
    slot: &mut CaseIR,
    port: &CaseOpening,
    insert: &PortInsertSpec,
    is_usb: bool,
    lateral: Vec2,
    outward: Vec2,
    center: Vec2,
    z: f64,
    config: &MechanicalConfiguration,
    targets: Vec<String>,
    diagnostics: &mut Vec<Finding>,
) {
    let corridor_half = port
        .points
        .first()
        .map(|start| {
            let inner = scale(add(*start, port.points[3.min(port.points.len() - 1)]), 0.5);
            distance(*start, inner)
        })
        .unwrap_or(0.0);
    if !corridor_half.is_finite() || corridor_half <= 1e-9 {
        return;
    }
    let corridor_width = 2.0 * corridor_half;
    let min_wall = super::dfm::minimum_wall(config).max(0.2);
    let (fits, _, _) =
        access::insert_fits_port(insert, corridor_width, port.height, min_wall, is_usb);
    if !fits {
        let mut blank_targets = targets;
        blank_targets.push(slot.body.id.clone());
        diagnostics.push(access::insert_clash_finding(
            insert,
            corridor_width,
            port.height,
            blank_targets,
        ));
        return;
    }
    // Aperture spans the corridor Z clipped to the plug (not the full plug),
    // so taller USB plugs keep printable top/bottom bridges connecting the
    // side cheeks; equal-height non-USB plugs cut edge to edge as before.
    let aperture_lo = port.z.max(z);
    let aperture_hi = (port.z + port.height).min(z + insert.height);
    if aperture_hi <= aperture_lo {
        return;
    }
    let half_corridor = scale(lateral, corridor_half);
    let through = scale(outward, insert.depth / 2.0 + THROUGH_WALL);
    let ring = ExactRing::from_polygon(&[
        sub(sub(center, half_corridor), through),
        add(sub(center, through), half_corridor),
        add(add(center, half_corridor), through),
        sub(add(center, through), half_corridor),
    ]);
    push_port_cut(&mut slot.body, ring, aperture_lo, aperture_hi);
}

/// Cut automatic board ports and attachment-emitted ports (such as a
/// daughterboard USB-C corridor) into walled enclosure bodies as
/// `BodyOp::SubtractPrism` ops tagged `FeatureSemantic::PortCutout`.
///
/// Each corridor is fitted to the finished wall of every straddled body:
/// seam-straddling ports split into exact Z-clipped shares (widening to the
/// insert pocket when a matching [`PortInsertSpec`] exists, settling the plug
/// as a `BodyOp::Extrude`), single-body ports snap to the nearest printable
/// face instead of leaving an unprintable film, and ports reaching no
/// enclosure wall warn once and are skipped. Bodies carry zero pre-populated
/// openings on entry: Stage 2 never stages raw auto-ports.
pub fn apply_ports(
    bodies: &mut [CaseIR],
    automatic: &[AutoPort],
    extra_ports: &[AutoPort],
    port_inserts: &[PortInsertSpec],
    config: &MechanicalConfiguration,
    findings: &mut Vec<Finding>,
) {
    for port in automatic.iter().chain(extra_ports) {
        cut_port(bodies, port, port_inserts, config, findings);
    }
}

/// Fit, snap, and split one port corridor into `BodyOp` cuts.
fn cut_port(
    bodies: &mut [CaseIR],
    port: &AutoPort,
    port_inserts: &[PortInsertSpec],
    config: &MechanicalConfiguration,
    findings: &mut Vec<Finding>,
) {
    // Single pre-cut traversal: retain index, Z overlap, and reach per body so
    // the recess check and split stage never recompute wall intersection.
    let straddled = straddled_bodies_with_reach(bodies, port);
    if straddled.is_empty() {
        // USB corridors block (no wall stock to cut is a structural miss);
        // non-USB keeps the legacy skip warning.
        if port.cable.is_some() {
            findings.push(access::missing_wall_finding(&port.part_id, port.max_reach));
        } else {
            findings.push(skipped(
                &port.part_id,
                &finished_wall_message(port.max_reach),
            ));
        }
        return;
    }
    // Final fitted recess: the finished shells (bezel growth, skirts) can sit
    // deeper than the pre-placement frame wall. The outermost fitted wall
    // across all straddled bodies must still seat the boot.
    if let Some(cable) = port.cable
        && let Some(fitted_reach) = straddled.iter().map(|(_, _, _, reach)| *reach).reduce(f64::max)
        && let Some(blocked) = access::check_recess(&port.part_id, fitted_reach, cable)
    {
        findings.push(blocked);
        return;
    }
    let insert = port_inserts
        .iter()
        .find(|spec| spec.port_id == port.part_id);
    // Single and multi-body share one path (per-body snap, pocket widening,
    // plug settle, stock verify) so inserts never diverge.
    split_port_across_bodies_with_radius(bodies, port, &straddled, insert, config, findings);
}

/// Finished-shell corridor for prepared-stock validation: `port.opening`
/// extended outward to the deepest fitted wall across every straddled body
/// (skirt shrouds, bezels, tongues), so the check crosses the same stock the
/// per-body cuts did. Falls back to the Stage 1 opening when the corridor is
/// degenerate or straddles nothing.
///
/// The corridor is a quad `[inner-left, outer-left, outer-right, inner-right]`
/// (see [`openings`] and `daughterboard.rs`); only the outer edge (`points[1]`,
/// `points[2]`) moves, anchored from the jamb midpoints. Non-quad openings
/// (rounded, malformed) fall back unextended.
pub fn fitted_corridor_opening(bodies: &[CaseIR], port: &AutoPort) -> CaseOpening {
    let mut points = port.opening.points.clone();
    // Fresh traversal (never reuses pre-cut reaches): prepared-stock validation
    // stays independent of the cut stage.
    let straddled = straddled_bodies_with_reach(bodies, port);
    if let Some(reach) = straddled.iter().map(|(_, _, _, reach)| *reach).reduce(f64::max)
        && let Some((out, anchors)) = corridor_anchors(&points)
        && points.len() == 4
    {
        fit_points_to_reach(&mut points, out, anchors, reach);
    }
    CaseOpening {
        points,
        z: port.opening.z,
        height: port.opening.height,
    }
}

/// Extend a cut span to a body face when it would otherwise leave a film of
/// stock thinner than `min_floor` against that face. Returns the adjusted
/// `(z, height)`; spans already reaching a face, or leaving at least
/// `min_floor`, are returned unchanged.
fn snap_span_to_faces(z: f64, height: f64, lo: f64, hi: f64, min_floor: f64) -> (f64, f64) {
    if !z.is_finite() || !height.is_finite() || height <= 0.0 || min_floor <= 0.0 {
        return (z, height);
    }
    let (mut z, mut height) = (z, height);
    if z > lo && z - lo < min_floor {
        height += z - lo;
        z = lo;
    }
    if z + height < hi && hi - (z + height) < min_floor {
        height = hi - z;
    }
    (z, height)
}

/// The minimum pocket floor the body's process can print.
fn min_pocket_floor(body: &CaseIR, config: &MechanicalConfiguration) -> f64 {
    super::dfm::process_profile(config, &body.body.id).map_or(0.8, |profile| {
        super::dfm::DfmRuleSet::for_profile(profile)
            .min_pocket_floor
            .0
    })
}

#[cfg(test)]
mod tests;
