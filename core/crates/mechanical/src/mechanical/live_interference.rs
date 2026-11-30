//! Fast synchronous live interference evaluator for interactive Case & Layout drags.
//!
//! The snapshot is built once per accepted `(scope, revision)` from the exact
//! keepout sequence the compiler uses (`keepouts::build_keepouts`, shared with
//! `MechanicalResolver::prepare_placement`); `evaluate_drag` then runs cheap
//! bounds-rejected 2D + Z-band tests per pointer move with no boolean overlay
//! and no document clone. Live hits are advisory: a red hit (`deficit_mm > 0`)
//! corresponds to a condition the post-commit compiler flags, while amber
//! hits (`near`, `deficit_mm <= 0`) may warn earlier than the compiler.

use super::keepouts::{KeepoutKind, KeepoutMap, edge_distance, mount_radius, mount_z_band};
use crate::geometry2d::{
    add, distance, inside_outline, is_finite_polygon, overlaps, points_bounds, regular_polygon,
    scale, segments_cross,
};
use crate::mechanical::change::MechanicalMountCollection;
use crate::mechanical::inputs::MechanicalInputs;
use crate::model::*;
use boardstudio_contracts::polygon_contains;

/// Maximum number of interference hits returned per `evaluate_drag` call,
/// sorted worst-first by `deficit_mm`.
pub const MAX_LIVE_HITS: usize = 8;

/// Z-overlap epsilon, matching `Keepout::intersects_z_range`.
const Z_EPSILON: f64 = 1e-6;
/// Peer-mount spacing beyond touching, matching `move_case_mount`.
const MOUNT_PEER_GAP_MM: f64 = 0.5;
/// Support end gap; mirrors `gasket::internal::TAB_MARGIN`.
const SUPPORT_END_GAP_MM: f64 = 0.5;

/// One retained keepout in a snapshot.
#[derive(Clone, Debug)]
struct SnapshotKeepout {
    owner: String,
    kind: KeepoutKind,
    points: Vec<Vec2>,
    bounds: (Vec2, Vec2),
    circle: Option<(Vec2, f64)>,
    z_range: (f64, f64),
    courtyard_only: bool,
}

/// Cached, immutable clearance context for one accepted `(scope, revision)`.
/// Built once at gesture Start (or first hover) and reused for every frame.
#[derive(Clone, Debug, Default)]
pub struct LiveClearanceSnapshot {
    keepouts: Vec<SnapshotKeepout>,
    base_rings: Vec<Contour>,
    outer: Vec<Contour>,
    holes: Vec<Vec<Vec2>>,
    supports: Vec<MechanicalGasketSupport>,
    tracks: Vec<MechanicalGasketTrack>,
    mounts: Vec<(Mount, MechanicalMountCollection)>,
    battery: Option<MechanicalBattery>,
    clearance: f64,
    gasket_pad_inner: f64,
    gasket_upper_z: Option<(f64, f64)>,
    minimum_wall: f64,
    settings_tolerance: f64,
    pcb_bottom: f64,
    plate_bottom: f64,
    suspension_top: f64,
    stack_range: (f64, f64),
    travel_down: f64,
    travel_up: f64,
    travel_tolerance: f64,
    tray_driver_radius: Option<f64>,
}

/// Classification of the obstacle blocking a dragged item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveBlockerKind {
    /// Switch housing or switch cutout.
    Switch,
    /// Hotswap socket body / clearance.
    HotswapSocket,
    /// MCU, display, or any component/module body.
    Component,
    /// Stabilizer footprint / wire zone.
    Stabilizer,
    /// Battery or cable corridor.
    Battery,
    /// Port access corridor or shell opening.
    Port,
    /// Outer wall, corner radius zone, or cavity wall.
    CaseWall,
    /// Suspension, closure, or tray-standoff mount.
    SiblingMount,
    /// Sibling gasket support or PCB/plate tab.
    SiblingGasket,
    /// Keycap envelope (for targets reaching the plate-top band).
    KeycapEnvelope,
}

/// World-space anchor for the interference marker / viewport callout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarkerPose {
    pub at: Vec2,
    pub z: f64,
}

/// Single interference or clearance-shortfall hit produced by `evaluate_drag`.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveInterference {
    pub target_id: String,
    pub blocker_id: String,
    pub kind: LiveBlockerKind,
    /// `> 0`: overlap / shortfall depth in mm (red). `<= 0` with `near == true`:
    /// inside required clearance but not yet touching (amber); magnitude is the
    /// remaining gap.
    pub deficit_mm: f64,
    pub near: bool,
    pub marker_pose: MarkerPose,
}

/// Pending dragged geometry evaluated against a `LiveClearanceSnapshot`.
#[derive(Clone, Debug, PartialEq)]
pub enum DragTarget {
    GasketSupport {
        support: MechanicalGasketSupport,
    },
    GasketTab {
        tab_id: String,
        outline: Vec<Vec2>,
        z: (f64, f64),
    },
    Mount {
        mount: Mount,
        collection: MechanicalMountCollection,
    },
    Port {
        opening_id: String,
        points: Vec<Vec2>,
        z: (f64, f64),
    },
    Battery {
        battery: MechanicalBattery,
    },
    Component {
        part_id: String,
        footprint: Vec<Vec2>,
        z: (f64, f64),
    },
}

impl LiveClearanceSnapshot {
    /// Normal outward offset (`env.pad_inner`) from `support.at` to the inner
    /// edge of the compiled gasket pad. Pad spans `[pad_inner, pad_inner + width]`
    /// along `support.normal`.
    pub fn gasket_pad_inner_offset(&self) -> f64 {
        self.gasket_pad_inner
    }

    /// Upper gasket pad Z band `(z_min, z_max)` when the gasket style seats an
    /// upper pad above the carrier; `None` when only a lower pad exists.
    pub fn gasket_pad_upper_z(&self, _support: &MechanicalGasketSupport) -> Option<(f64, f64)> {
        self.gasket_upper_z
    }

    /// Evaluate `target` against this snapshot while additionally ignoring the
    /// owner ids in `extra_ignore` (e.g. co-dragged sibling parts in a Layout
    /// group drag so they do not collide with their own pre-drag positions).
    pub fn evaluate_drag_ignoring(
        &self,
        target: &DragTarget,
        extra_ignore: &[String],
    ) -> Vec<LiveInterference> {
        evaluate(self, target, extra_ignore)
    }
}

fn sanitized(value: f64) -> f64 {
    if value.is_finite() && value >= 0.0 {
        value
    } else {
        0.0
    }
}

/// Builds an immutable clearance snapshot from the effective inputs and resolved
/// mechanical assembly for one accepted `(scope, revision)`.
///
/// `document` is the effective document `assembly` was resolved from (already
/// mirrored for a flipped half); `inputs` supplies the resolved configuration,
/// board contours, and pair-linked gasket supports for the same scope. Keepouts
/// come from the compiler's own `build_keepouts` sequence run on a throwaway
/// resolver, so switches, sockets, component/module volumes, stabilizers,
/// battery/cable, port corridors, and existing hardware match the compiler
/// exactly.
pub fn build_live_snapshot(
    document: &ProjectDoc,
    inputs: &MechanicalInputs,
    assembly: &MechanicalAssembly,
) -> LiveClearanceSnapshot {
    let config = super::stack::resolve_profiles(document, &inputs.configuration)
        .map(|stage| stage.config)
        .unwrap_or_else(|| inputs.configuration.clone());
    let board = document.boards.iter().find(|b| b.id == config.board_id);
    // Mirror `resolve`: swap in the tabbed board outline before placement so
    // keepouts, base rings, and the frame all see the compiler's contours.
    let effective;
    let contours: &[Contour] = match board {
        Some(board) => match super::gasket_board_outline(document, &config, board) {
            Ok(Some(outline)) => {
                effective = outline.board_contours;
                &effective
            }
            _ => &inputs.board_contours,
        },
        None => &inputs.board_contours,
    };
    let (keepout_map, frame) = match board {
        Some(board) => {
            let mut resolver = super::MechanicalResolver {
                document,
                config: &config,
                result: super::empty_assembly(document.revision, contours),
            };
            let frame = resolver.resolve_frame_contours(contours);
            let built = super::keepouts::build_keepouts(&mut resolver, board, contours, &frame);
            (built.keepouts, frame)
        }
        None => {
            let frame = super::expanded_outline(
                contours,
                config.wall_thickness + config.clearance,
                document.revision,
            )
            .unwrap_or_else(|_| contours.to_vec());
            (KeepoutMap::from_configuration(&config), frame)
        }
    };
    // Walls come from the final compiled shell silhouette (gasket envelope
    // and auto-closure bezel expansion included), never a re-derived offset.
    let outer = assembly_outer_rings(assembly).unwrap_or(frame);
    let keepouts = keepout_map
        .entries()
        .iter()
        .map(|entry| SnapshotKeepout {
            owner: entry.owner.clone(),
            kind: entry.kind,
            points: entry.points.clone(),
            bounds: entry.bounds,
            circle: entry.circle,
            z_range: entry.z_range,
            courtyard_only: entry.courtyard_only,
        })
        .collect();
    let mut holes: Vec<Vec<Vec2>> = Vec::new();
    for contour in contours.iter().chain(outer.iter()).filter(|c| c.hole) {
        if !holes.contains(&contour.points) {
            holes.push(contour.points.clone());
        }
    }
    let mut supports = assembly.gasket_supports.clone();
    for support in &inputs.gasket_supports {
        if !supports.iter().any(|known| known.id == support.id) {
            supports.push(support.clone());
        }
    }
    let default_settings;
    let settings = match config.internal_gasket.as_ref() {
        Some(settings) => settings,
        None => {
            default_settings = super::default_internal_gasket();
            &default_settings
        }
    };
    let is_gasket = match &config.architecture {
        Some(architecture) => matches!(architecture, EnclosureArchitecture::Gasket { .. }),
        None => config.mount == MechanicalMount::Gasket,
    };
    let mut mounts: Vec<(Mount, MechanicalMountCollection)> = config
        .mounts
        .iter()
        .cloned()
        .map(|mount| (mount, MechanicalMountCollection::Suspension))
        .collect();
    let mut closure_mounts: Vec<Mount> = config.closure_mounts.iter().flatten().cloned().collect();
    // Mirror `resolve` (auto closures are adopted and added as keepouts when
    // none are authored) and the internal gasket compiler (its closures are
    // compiled shell bosses): adopt the resolved assembly's closure mounts
    // so dragging into one is never a false green.
    if config.closure_mounts.is_none() || is_gasket {
        for mount in &assembly.suggested_mounts {
            if let Some(existing) = closure_mounts.iter_mut().find(|m| m.id == mount.id) {
                existing.clone_from(mount);
            } else {
                closure_mounts.push(mount.clone());
            }
        }
    }
    mounts.extend(
        closure_mounts
            .into_iter()
            .map(|mount| (mount, MechanicalMountCollection::Closure)),
    );
    let (travel_down, travel_up, travel_tolerance) = if !is_gasket {
        (0.0, 0.0, 0.0)
    } else if let Some(EnclosureArchitecture::Gasket {
        compression: Some(spec),
        ..
    }) = &config.architecture
        && [
            spec.downward_travel_mm,
            spec.upward_travel_mm,
            spec.tolerance_mm,
        ]
        .iter()
        .all(|value| value.is_finite() && *value >= 0.0)
    {
        (
            spec.downward_travel_mm,
            spec.upward_travel_mm,
            spec.tolerance_mm,
        )
    } else {
        let travel = sanitized(
            config
                .gasket_travel
                .unwrap_or(super::gasket::INTERNAL_GASKET_TRAVEL),
        );
        (travel, travel, sanitized(settings.tolerance))
    };
    let is_tray = match &config.architecture {
        Some(architecture) => matches!(architecture, EnclosureArchitecture::Tray),
        None => config.mount == MechanicalMount::Tray,
    };
    let tray_driver_radius = if is_tray {
        let radius = super::compilers::TRAY_PLATE_DRIVER_HOLE_MM / 2.0
            + crate::mechanical_checks::minimum_web(&config);
        (radius.is_finite() && radius > 0.0).then_some(radius)
    } else {
        None
    };
    let (derived_pad_inner, gasket_upper_z) = derive_gasket_pads(assembly, &supports);
    let gasket_pad_inner = derived_pad_inner.unwrap_or_else(|| {
        if is_gasket {
            // No compiled pad bodies (e.g. O-ring cord or a blocked build):
            // fall back to the envelope front offset plus the tab margin.
            let lateral = match &config.architecture {
                Some(EnclosureArchitecture::Gasket {
                    compression: Some(spec),
                    ..
                }) => spec.lateral_clearance_mm,
                _ => 0.0,
            };
            let front = (settings.support_clearance.unwrap_or(config.clearance)
                + settings.tolerance)
                .max(lateral);
            sanitized(front) + SUPPORT_END_GAP_MM
        } else {
            0.0
        }
    });
    LiveClearanceSnapshot {
        keepouts,
        base_rings: contours.to_vec(),
        outer,
        holes,
        supports,
        tracks: assembly.gasket_tracks.clone(),
        mounts,
        battery: config.battery.clone(),
        clearance: sanitized(config.clearance),
        gasket_pad_inner,
        gasket_upper_z,
        minimum_wall: sanitized(settings.minimum_wall) + sanitized(settings.tolerance),
        settings_tolerance: sanitized(settings.tolerance),
        pcb_bottom: keepout_map.pcb_bottom(),
        plate_bottom: keepout_map.plate_bottom(),
        suspension_top: keepout_map.suspension_top(),
        stack_range: keepout_map.stack_range(),
        travel_down,
        travel_up,
        travel_tolerance,
        tray_driver_radius,
    }
}

/// Final compiled shell silhouette: the resolved bottom body's contours
/// (includes the gasket envelope and auto-closure bezel expansion).
fn assembly_outer_rings(assembly: &MechanicalAssembly) -> Option<Vec<Contour>> {
    let bottom = assembly
        .case
        .bodies
        .iter()
        .find(|entry| entry.body.id == "bottom")?;
    bottom
        .contours
        .iter()
        .any(|contour| !contour.hole && contour.points.len() >= 3)
        .then(|| bottom.contours.clone())
}

/// Recover `env.pad_inner` and the upper pad Z band from the compiled gasket
/// pad bodies in `assembly` (zero drift: no envelope recomputation). Rect
/// and sock pads expose `pad_inner` as their inner edge; the tadpole bulb is
/// centred at `pad_inner + width / 2`.
fn derive_gasket_pads(
    assembly: &MechanicalAssembly,
    supports: &[MechanicalGasketSupport],
) -> (Option<f64>, Option<(f64, f64)>) {
    let body = |id: &str| {
        assembly
            .case
            .bodies
            .iter()
            .find(|entry| entry.body.id == id)
    };
    let mut pad_inner = None;
    let mut upper = None;
    for support in supports {
        if upper.is_none() {
            upper = ["upper", "sock-upper", "tadpole-upper"]
                .iter()
                .find_map(|suffix| body(&format!("gasket:{}:{suffix}", support.id)))
                .and_then(|entry| entry.body.z.map(|z| (z, z + entry.body.thickness)))
                .filter(|band| valid_band(*band).is_some());
        }
        if pad_inner.is_none() {
            let along_normal = |point: Vec2| {
                (point.x - support.at.x) * support.normal.x
                    + (point.y - support.at.y) * support.normal.y
            };
            pad_inner = ["lower", "sock"]
                .iter()
                .find_map(|suffix| body(&format!("gasket:{}:{suffix}", support.id)))
                .and_then(|entry| {
                    entry
                        .contours
                        .iter()
                        .filter(|contour| !contour.hole)
                        .flat_map(|contour| contour.points.iter())
                        .map(|point| along_normal(*point))
                        .fold(None, |acc: Option<f64>, value| {
                            Some(acc.map_or(value, |best| best.min(value)))
                        })
                })
                .or_else(|| {
                    body(&format!("gasket:{}:tadpole", support.id)).and_then(|entry| {
                        let points: Vec<Vec2> = entry
                            .contours
                            .iter()
                            .filter(|contour| !contour.hole)
                            .flat_map(|contour| contour.points.iter().copied())
                            .collect();
                        (!points.is_empty())
                            .then(|| along_normal(centroid(&points)) - support.width / 2.0)
                    })
                })
                .filter(|value| value.is_finite() && *value >= 0.0);
        }
        if pad_inner.is_some() && upper.is_some() {
            break;
        }
    }
    (pad_inner, upper)
}

/// One lowered footprint: polygon plus optional circle fast path over one Z band.
struct LoweredShape {
    points: Vec<Vec2>,
    bounds: (Vec2, Vec2),
    circle: Option<(Vec2, f64)>,
    z_band: (f64, f64),
    required: f64,
    ignore_keycap: bool,
}

/// A `DragTarget` lowered to shared shapes plus ignore/wall parameters.
struct Lowered {
    target_id: String,
    shapes: Vec<LoweredShape>,
    ignore_owners: Vec<String>,
    wall_required: f64,
}

fn valid_band(z: (f64, f64)) -> Option<(f64, f64)> {
    (z.0.is_finite() && z.1.is_finite() && z.1 > z.0).then_some(z)
}

fn finite_point(point: Vec2) -> bool {
    point.x.is_finite() && point.y.is_finite()
}

fn shape(points: Vec<Vec2>, z_band: (f64, f64), required: f64) -> Option<LoweredShape> {
    if !is_finite_polygon(&points) {
        return None;
    }
    Some(LoweredShape {
        bounds: points_bounds(&points),
        points,
        circle: None,
        z_band: valid_band(z_band)?,
        required: sanitized(required),
        ignore_keycap: false,
    })
}

fn circle_shape(at: Vec2, radius: f64, z_band: (f64, f64), required: f64) -> Option<LoweredShape> {
    let mut lowered = shape(
        regular_polygon(at, radius, radius, 32, true),
        z_band,
        required,
    )?;
    lowered.circle = Some((at, radius));
    Some(lowered)
}

/// Compiled gasket pad footprint (plan §3.3): spans
/// `[pad_inner, pad_inner + width]` outward along `normal` from `at`, via
/// the compiler's own `gasket_pad_footprint`; `None` for degenerate geometry.
fn support_points(
    snapshot: &LiveClearanceSnapshot,
    support: &MechanicalGasketSupport,
) -> Option<Vec<Vec2>> {
    if !finite_point(support.at)
        || !finite_point(support.tangent)
        || !finite_point(support.normal)
        || !support.length.is_finite()
        || support.length <= 0.0
        || !support.width.is_finite()
        || support.width <= 0.0
        || !snapshot.gasket_pad_inner.is_finite()
        || snapshot.gasket_pad_inner < 0.0
        || distance(support.tangent, Vec2 { x: 0.0, y: 0.0 }) <= 1e-9
        || distance(support.normal, Vec2 { x: 0.0, y: 0.0 }) <= 1e-9
    {
        return None;
    }
    let points = super::gasket::gasket_pad_footprint(
        support.at,
        support.tangent,
        support.normal,
        support.length,
        support.width,
        snapshot.gasket_pad_inner,
    );
    is_finite_polygon(&points).then_some(points)
}

fn is_self_or_pair(target: &MechanicalGasketSupport, sibling: &MechanicalGasketSupport) -> bool {
    sibling.id == target.id
        || target.pair_id.as_deref() == Some(sibling.id.as_str())
        || sibling.pair_id.as_deref() == Some(target.id.as_str())
        || (target.pair_id.is_some() && target.pair_id == sibling.pair_id)
}

fn widened(snapshot: &LiveClearanceSnapshot, z: (f64, f64)) -> (f64, f64) {
    (
        z.0 - snapshot.travel_down - snapshot.travel_tolerance,
        z.1 + snapshot.travel_up + snapshot.travel_tolerance,
    )
}

fn lower(snapshot: &LiveClearanceSnapshot, target: &DragTarget) -> Option<Lowered> {
    match target {
        DragTarget::GasketSupport { support } => {
            if !support.z.is_finite() || !support.thickness.is_finite() || support.thickness <= 0.0
            {
                return None;
            }
            // Group 4: gasket travel widens the Z band without sweeping XY.
            let z = widened(snapshot, (support.z, support.z + support.thickness));
            let required = snapshot.clearance.max(snapshot.settings_tolerance);
            let mut ignore_owners = vec![support.id.clone()];
            if let Some(pair) = snapshot
                .supports
                .iter()
                .find(|sibling| sibling.id != support.id && is_self_or_pair(support, sibling))
            {
                ignore_owners.push(pair.id.clone());
            }
            let points = support_points(snapshot, support)?;
            let mut shapes = vec![shape(points.clone(), z, required)?];
            // The upper pad (when the style seats one) drags with the support
            // on the same footprint above the carrier.
            if let Some(upper) = snapshot.gasket_upper_z
                && let Some(upper_shape) = shape(points, widened(snapshot, upper), required)
            {
                shapes.push(upper_shape);
            }
            Some(Lowered {
                target_id: support.id.clone(),
                shapes,
                ignore_owners,
                wall_required: snapshot.minimum_wall,
            })
        }
        DragTarget::GasketTab { tab_id, outline, z } => Some(Lowered {
            target_id: tab_id.clone(),
            shapes: vec![shape(
                outline.clone(),
                widened(snapshot, *z),
                snapshot.clearance,
            )?],
            ignore_owners: vec![tab_id.clone()],
            wall_required: snapshot.minimum_wall,
        }),
        DragTarget::Mount { mount, collection } => {
            if !finite_point(mount.at) {
                return None;
            }
            let radius = mount_radius(mount)?;
            let band = mount_z_band(
                mount,
                mount_top(snapshot, mount, *collection),
                snapshot.stack_range,
            );
            let required = snapshot.clearance.max(0.2);
            let mut shapes = vec![circle_shape(mount.at, radius, band, required)?];
            // Tray standoffs also test the driver-access radius above the PCB,
            // mirroring `MountSearch::upper_clearance` (keycaps ignored there).
            if *collection == MechanicalMountCollection::Suspension
                && let Some(driver_radius) = snapshot.tray_driver_radius
                && let Some(mut upper) = circle_shape(
                    mount.at,
                    driver_radius,
                    (snapshot.pcb_bottom, snapshot.stack_range.1),
                    0.0,
                )
            {
                upper.ignore_keycap = true;
                shapes.push(upper);
            }
            // The boss radius already carries the radial wall around the hole
            // (`hole/2 + radial_wall`) and `outer` is the shell exterior, so
            // the wall only owes the placement setback beyond the boss edge —
            // requiring a further `radial_wall` double-counts it.
            Some(Lowered {
                target_id: mount.id.clone(),
                shapes,
                ignore_owners: vec![mount.id.clone()],
                wall_required: required,
            })
        }
        DragTarget::Port {
            opening_id,
            points,
            z,
        } => Some(Lowered {
            target_id: opening_id.clone(),
            shapes: vec![shape(points.clone(), *z, snapshot.clearance)?],
            ignore_owners: vec![opening_id.clone()],
            wall_required: snapshot.clearance,
        }),
        DragTarget::Battery { battery } => {
            if !finite_point(battery.at)
                || !finite_point(battery.cable_exit)
                || ![battery.size.x, battery.size.y, battery.size.z]
                    .iter()
                    .all(|value| value.is_finite() && *value > 0.0)
            {
                return None;
            }
            // The keepout envelope already carries the clearance margin, so no
            // extra clearance is required against it (as in `placement::battery`).
            let points = super::part_geometry::battery_keepout(battery, snapshot.clearance);
            Some(Lowered {
                target_id: "battery".into(),
                shapes: vec![shape(
                    points,
                    (snapshot.pcb_bottom - battery.size.z, snapshot.pcb_bottom),
                    0.0,
                )?],
                ignore_owners: vec!["battery".into()],
                wall_required: 0.0,
            })
        }
        DragTarget::Component {
            part_id,
            footprint,
            z,
        } => Some(Lowered {
            target_id: part_id.clone(),
            shapes: vec![shape(footprint.clone(), *z, snapshot.clearance)?],
            ignore_owners: vec![part_id.clone()],
            wall_required: snapshot.clearance,
        }),
    }
}

fn z_overlaps(a: (f64, f64), b: (f64, f64)) -> bool {
    a.0 < b.1 - Z_EPSILON && a.1 > b.0 + Z_EPSILON
}

fn z_overlap_mid(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0.max(b.0) + a.1.min(b.1)) / 2.0
}

fn centroid(points: &[Vec2]) -> Vec2 {
    let mut sum = Vec2 { x: 0.0, y: 0.0 };
    for point in points {
        sum = add(sum, *point);
    }
    if points.is_empty() {
        sum
    } else {
        scale(sum, 1.0 / points.len() as f64)
    }
}

fn closest_on_segment(point: Vec2, from: Vec2, to: Vec2) -> Vec2 {
    let edge = Vec2 {
        x: to.x - from.x,
        y: to.y - from.y,
    };
    let length_sq = edge.x * edge.x + edge.y * edge.y;
    if length_sq <= 0.0 {
        return from;
    }
    let t =
        (((point.x - from.x) * edge.x + (point.y - from.y) * edge.y) / length_sq).clamp(0.0, 1.0);
    add(from, scale(edge, t))
}

/// Closest point on a closed ring to `point`, with its distance.
fn closest_on_ring(ring: &[Vec2], point: Vec2) -> (Vec2, f64) {
    let mut best = (point, f64::INFINITY);
    for (from, to) in ring
        .iter()
        .zip(ring.iter().cycle().skip(1))
        .take(ring.len())
    {
        let candidate = closest_on_segment(point, *from, *to);
        let gap = distance(point, candidate);
        if gap < best.1 {
            best = (candidate, gap);
        }
    }
    best
}

/// Signed gap between two footprints plus a marker anchor: positive when
/// disjoint (closest-approach distance), negative when overlapping
/// (approximate penetration, `-min_edge_distance_to_boundary`), zero when
/// touching. Exact for circle pairs; documented approximation otherwise.
fn signed_gap(
    a_points: &[Vec2],
    a_circle: Option<(Vec2, f64)>,
    b_points: &[Vec2],
    b_circle: Option<(Vec2, f64)>,
) -> (f64, Vec2) {
    if let (Some((a_at, a_radius)), Some((b_at, b_radius))) = (a_circle, b_circle) {
        let center_distance = distance(a_at, b_at);
        let gap = center_distance - (a_radius + b_radius);
        let marker = if center_distance > 1e-12 {
            let direction = scale(
                Vec2 {
                    x: b_at.x - a_at.x,
                    y: b_at.y - a_at.y,
                },
                1.0 / center_distance,
            );
            let a_edge = add(a_at, scale(direction, a_radius));
            let b_edge = add(b_at, scale(direction, -b_radius));
            scale(add(a_edge, b_edge), 0.5)
        } else {
            a_at
        };
        return (gap, marker);
    }
    if let Some((at, radius)) = a_circle {
        let (closest, to_boundary) = closest_on_ring(b_points, at);
        let gap = if polygon_contains(b_points, at) {
            -(to_boundary + radius)
        } else {
            to_boundary - radius
        };
        return (gap, closest);
    }
    if let Some((at, radius)) = b_circle {
        let (closest, to_boundary) = closest_on_ring(a_points, at);
        let gap = if polygon_contains(a_points, at) {
            -(to_boundary + radius)
        } else {
            to_boundary - radius
        };
        return (gap, closest);
    }
    let mut closest_pair = (centroid(a_points), centroid(b_points));
    let mut ring_gap = f64::INFINITY;
    for vertex in a_points {
        let (closest, gap) = closest_on_ring(b_points, *vertex);
        if gap < ring_gap {
            ring_gap = gap;
            closest_pair = (*vertex, closest);
        }
    }
    for vertex in b_points {
        let (closest, gap) = closest_on_ring(a_points, *vertex);
        if gap < ring_gap {
            ring_gap = gap;
            closest_pair = (closest, *vertex);
        }
    }
    let marker = scale(add(closest_pair.0, closest_pair.1), 0.5);
    let inside_a: Vec<Vec2> = a_points
        .iter()
        .copied()
        .filter(|point| polygon_contains(b_points, *point))
        .collect();
    let inside_b: Vec<Vec2> = b_points
        .iter()
        .copied()
        .filter(|point| polygon_contains(a_points, *point))
        .collect();
    // Fast disjoint path: separated rings with no containment cannot overlap.
    if inside_a.is_empty() && inside_b.is_empty() && ring_gap > 0.0 {
        return (ring_gap, marker);
    }
    // Overlap is decided by area, separately from depth: `polygon_contains`
    // counts on-boundary vertices as inside, so shared-edge overlaps would
    // otherwise measure zero depth and read as touching/clear.
    if !overlaps(a_points, b_points) {
        return (ring_gap, marker);
    }
    // Overlapping (positive area): never return a non-negative gap. Depth is
    // measured from strictly interior vertices only; on-boundary vertices
    // (depth ~0) are ignored.
    let mut penetration = f64::INFINITY;
    let mut deepest = marker;
    for (vertices, ring) in [(&inside_a, b_points), (&inside_b, a_points)] {
        for vertex in vertices {
            let depth = edge_distance(ring, *vertex);
            if depth > 1e-9 && depth < penetration {
                penetration = depth;
                deepest = *vertex;
            }
        }
    }
    if !penetration.is_finite() {
        // Shared-edge overlap/containment or a pure edge crossing: fall back
        // to centroid depth when a centroid lies strictly inside.
        for (points, ring) in [(a_points, b_points), (b_points, a_points)] {
            let centre = centroid(points);
            if polygon_contains(ring, centre) {
                let depth = edge_distance(ring, centre);
                if depth > 1e-9 && depth < penetration {
                    penetration = depth;
                    deepest = centre;
                }
            }
        }
    }
    if !penetration.is_finite() {
        // Every sample lies on the boundary (e.g. a full-height strip
        // overlap): report a small negative epsilon, never a clear gap.
        penetration = 1e-6;
    }
    (-penetration, deepest)
}

/// Red/amber classification shared by every check group: overlap is always
/// red; a shortfall is red except where `amber_shortfall` downgrades it
/// (courtyard-only keepouts per §6.2, walls, and siblings).
fn classify(gap: f64, required: f64, amber_shortfall: bool) -> Option<(f64, bool)> {
    if gap < 0.0 {
        Some((required - gap, false))
    } else if gap < required {
        if amber_shortfall {
            Some((-gap, true))
        } else {
            Some((required - gap, false))
        }
    } else {
        None
    }
}

fn blocker_kind(kind: KeepoutKind, is_mount_owner: bool) -> LiveBlockerKind {
    match kind {
        KeepoutKind::SwitchCutout | KeepoutKind::SwitchHousing => LiveBlockerKind::Switch,
        KeepoutKind::HotswapSocket => LiveBlockerKind::HotswapSocket,
        KeepoutKind::ComponentBody | KeepoutKind::ModuleVolume => LiveBlockerKind::Component,
        KeepoutKind::Stabilizer => LiveBlockerKind::Stabilizer,
        KeepoutKind::BatteryAndCable => LiveBlockerKind::Battery,
        KeepoutKind::PortAccessCorridor => LiveBlockerKind::Port,
        KeepoutKind::KeycapEnvelope => LiveBlockerKind::KeycapEnvelope,
        KeepoutKind::ExistingHardware => {
            if is_mount_owner {
                LiveBlockerKind::SiblingMount
            } else {
                LiveBlockerKind::Component
            }
        }
    }
}

/// Group 1: snapshot keepouts.
fn check_keepouts(
    snapshot: &LiveClearanceSnapshot,
    lowered: &Lowered,
    hits: &mut Vec<LiveInterference>,
) {
    for shape in &lowered.shapes {
        for entry in &snapshot.keepouts {
            if lowered.ignore_owners.contains(&entry.owner)
                || (shape.ignore_keycap && entry.kind == KeepoutKind::KeycapEnvelope)
                || !z_overlaps(shape.z_band, entry.z_range)
            {
                continue;
            }
            let is_mount_owner = snapshot
                .mounts
                .iter()
                .any(|(mount, _)| mount.id == entry.owner);
            // Mount hardware is reported once, by the sibling group.
            if entry.kind == KeepoutKind::ExistingHardware && is_mount_owner {
                continue;
            }
            // The battery/cable envelope already includes its clearance margin.
            let required = if entry.kind == KeepoutKind::BatteryAndCable {
                0.0
            } else {
                shape.required
            };
            let (shape_min, shape_max) = shape.bounds;
            let (entry_min, entry_max) = entry.bounds;
            let dx = (shape_min.x - entry_max.x).max(entry_min.x - shape_max.x);
            let dy = (shape_min.y - entry_max.y).max(entry_min.y - shape_max.y);
            if dx.max(dy) > required && dx.hypot(dy) > required {
                continue;
            }
            let (gap, marker) =
                signed_gap(&shape.points, shape.circle, &entry.points, entry.circle);
            let Some((deficit_mm, near)) = classify(gap, required, entry.courtyard_only) else {
                continue;
            };
            hits.push(LiveInterference {
                target_id: lowered.target_id.clone(),
                blocker_id: if entry.owner.is_empty() {
                    match entry.kind {
                        KeepoutKind::PortAccessCorridor => "port".into(),
                        _ => "keepout".into(),
                    }
                } else {
                    entry.owner.clone()
                },
                kind: blocker_kind(entry.kind, is_mount_owner),
                deficit_mm,
                near,
                marker_pose: MarkerPose {
                    at: marker,
                    z: z_overlap_mid(shape.z_band, entry.z_range),
                },
            });
        }
    }
}

/// Whether the footprint crosses any solid ring of `contours`, returning an
/// approximate outside penetration and marker when it does.
fn wall_crossing(shape: &LoweredShape, contours: &[Contour]) -> Option<(f64, Vec2)> {
    let mut penetration = 0.0_f64;
    let mut marker = centroid(&shape.points);
    let mut crossed = false;
    for vertex in &shape.points {
        if !inside_outline(*vertex, contours) {
            crossed = true;
            let outside = contours
                .iter()
                .filter(|contour| !contour.hole)
                .map(|contour| edge_distance(&contour.points, *vertex))
                .fold(f64::INFINITY, f64::min);
            if outside.is_finite() && outside >= penetration {
                penetration = outside;
                marker = *vertex;
            }
        }
    }
    if !crossed {
        // All vertices inside can still bridge a concave wall or a corner.
        let bridges = shape
            .points
            .iter()
            .zip(shape.points.iter().cycle().skip(1))
            .take(shape.points.len())
            .any(|(from, to)| {
                contours
                    .iter()
                    .filter(|contour| !contour.hole)
                    .any(|contour| {
                        contour
                            .points
                            .iter()
                            .zip(contour.points.iter().cycle().skip(1))
                            .take(contour.points.len())
                            .any(|(wall_from, wall_to)| {
                                segments_cross(*from, *to, *wall_from, *wall_to)
                            })
                    })
            });
        if bridges {
            let depth = shape
                .points
                .iter()
                .map(|vertex| {
                    contours
                        .iter()
                        .filter(|contour| !contour.hole)
                        .map(|contour| edge_distance(&contour.points, *vertex))
                        .fold(f64::INFINITY, f64::min)
                })
                .fold(f64::INFINITY, f64::min);
            return Some((if depth.is_finite() { depth } else { 0.0 }, marker));
        }
        return None;
    }
    Some((penetration, marker))
}

/// Remaining wall inside `outer`: the minimum footprint-to-wall distance.
/// Corner hits fall out of the tessellated corner arc distance directly.
fn wall_margin(shape: &LoweredShape, outer: &[Contour]) -> (f64, Vec2) {
    let mut margin = f64::INFINITY;
    let mut marker = centroid(&shape.points);
    for contour in outer.iter().filter(|contour| !contour.hole) {
        let (gap, at) = if let Some((center, radius)) = shape.circle {
            let (closest, to_wall) = closest_on_ring(&contour.points, center);
            (to_wall - radius, closest)
        } else {
            let mut ring_gap = f64::INFINITY;
            let mut ring_at = marker;
            for vertex in &shape.points {
                let (closest, gap) = closest_on_ring(&contour.points, *vertex);
                if gap < ring_gap {
                    ring_gap = gap;
                    ring_at = closest;
                }
            }
            for vertex in &contour.points {
                let (closest, gap) = closest_on_ring(&shape.points, *vertex);
                if gap < ring_gap {
                    ring_gap = gap;
                    ring_at = closest;
                }
            }
            (ring_gap, ring_at)
        };
        if gap < margin {
            margin = gap;
            marker = at;
        }
    }
    (margin, marker)
}

/// Group 2: outer walls/corners, interior holes, and (for batteries, whose
/// compiler check requires containment) the base PCB rings. Walls span the
/// full stack, so this group applies no Z band.
fn check_walls(
    snapshot: &LiveClearanceSnapshot,
    lowered: &Lowered,
    target: &DragTarget,
    hits: &mut Vec<LiveInterference>,
) {
    let Some(shape) = lowered.shapes.first() else {
        return;
    };
    let z_mid = (shape.z_band.0 + shape.z_band.1) / 2.0;
    let push_wall = |blocker_id: &str, gap: f64, marker: Vec2, hits: &mut Vec<LiveInterference>| {
        if let Some((deficit_mm, near)) = classify(gap, lowered.wall_required, true) {
            hits.push(LiveInterference {
                target_id: lowered.target_id.clone(),
                blocker_id: blocker_id.into(),
                kind: LiveBlockerKind::CaseWall,
                deficit_mm,
                near,
                marker_pose: MarkerPose {
                    at: marker,
                    z: z_mid,
                },
            });
        }
    };
    if !snapshot.outer.is_empty() {
        if let Some((penetration, marker)) = wall_crossing(shape, &snapshot.outer) {
            push_wall("case-wall", -penetration, marker, hits);
        } else {
            let (margin, marker) = wall_margin(shape, &snapshot.outer);
            if margin.is_finite() {
                push_wall("case-wall", margin, marker, hits);
            }
        }
    }
    for hole in &snapshot.holes {
        let (gap, marker) = signed_gap(&shape.points, shape.circle, hole, None);
        push_wall("case-hole", gap, marker, hits);
    }
    if matches!(target, DragTarget::Battery { .. })
        && !snapshot.base_rings.is_empty()
        && let Some((penetration, marker)) = wall_crossing(shape, &snapshot.base_rings)
    {
        push_wall("case-wall", -penetration, marker, hits);
    }
}

fn mount_top(
    snapshot: &LiveClearanceSnapshot,
    mount: &Mount,
    collection: MechanicalMountCollection,
) -> f64 {
    match collection {
        MechanicalMountCollection::Closure => snapshot.plate_bottom,
        MechanicalMountCollection::Suspension => {
            if mount
                .id
                .starts_with(super::placement::MOUNT_PROPOSAL_PREFIX)
            {
                snapshot.plate_bottom
            } else {
                snapshot.suspension_top
            }
        }
    }
}

/// Along-track end gap for two supports sharing a snapshot track, when their
/// anchors both fall on it. Zero-length tracks are ignored.
fn track_end_gap(
    snapshot: &LiveClearanceSnapshot,
    a: &MechanicalGasketSupport,
    b: &MechanicalGasketSupport,
) -> Option<f64> {
    let track = snapshot.tracks.iter().find(|track| {
        track.region_id == a.region_id
            && a.region_id == b.region_id
            && a.anchor.is_finite()
            && b.anchor.is_finite()
            && track.start_anchor <= track.end_anchor
            && a.anchor >= track.start_anchor
            && a.anchor <= track.end_anchor
            && b.anchor >= track.start_anchor
            && b.anchor <= track.end_anchor
    })?;
    let axis = Vec2 {
        x: track.end.x - track.start.x,
        y: track.end.y - track.start.y,
    };
    let track_length = distance(track.start, track.end);
    if !track_length.is_finite() || track_length <= 1e-9 {
        return None;
    }
    let direction = scale(axis, 1.0 / track_length);
    let along =
        |at: Vec2| (at.x - track.start.x) * direction.x + (at.y - track.start.y) * direction.y;
    Some((along(a.at) - along(b.at)).abs() - (a.length + b.length) / 2.0)
}

/// Group 3: sibling mounts, gasket supports, and (fallback) battery.
fn check_siblings(
    snapshot: &LiveClearanceSnapshot,
    lowered: &Lowered,
    target: &DragTarget,
    hits: &mut Vec<LiveInterference>,
) {
    let Some(shape) = lowered.shapes.first() else {
        return;
    };
    let target_mount_id = match target {
        DragTarget::Mount { mount, .. } => Some(mount.id.as_str()),
        _ => None,
    };
    for (mount, collection) in &snapshot.mounts {
        if target_mount_id == Some(mount.id.as_str()) || lowered.ignore_owners.contains(&mount.id) {
            continue;
        }
        let Some(radius) = mount_radius(mount) else {
            continue;
        };
        if !finite_point(mount.at) {
            continue;
        }
        let band = mount_z_band(
            mount,
            mount_top(snapshot, mount, *collection),
            snapshot.stack_range,
        );
        let Some(band) = valid_band(band) else {
            continue;
        };
        if !z_overlaps(shape.z_band, band) {
            continue;
        }
        let points = regular_polygon(mount.at, radius, radius, 32, true);
        let (gap, marker) = signed_gap(
            &shape.points,
            shape.circle,
            &points,
            Some((mount.at, radius)),
        );
        let required = if target_mount_id.is_some() {
            MOUNT_PEER_GAP_MM
        } else {
            snapshot.clearance
        };
        if let Some((deficit_mm, near)) = classify(gap, required, true) {
            hits.push(LiveInterference {
                target_id: lowered.target_id.clone(),
                blocker_id: mount.id.clone(),
                kind: LiveBlockerKind::SiblingMount,
                deficit_mm,
                near,
                marker_pose: MarkerPose {
                    at: marker,
                    z: z_overlap_mid(shape.z_band, band),
                },
            });
        }
    }
    let target_support = match target {
        DragTarget::GasketSupport { support } => Some(support),
        _ => None,
    };
    for sibling in &snapshot.supports {
        if target_support.is_some_and(|support| is_self_or_pair(support, sibling))
            || lowered.ignore_owners.contains(&sibling.id)
        {
            continue;
        }
        let Some(points) = support_points(snapshot, sibling) else {
            continue;
        };
        let Some(band) = valid_band((sibling.z, sibling.z + sibling.thickness)) else {
            continue;
        };
        if !z_overlaps(shape.z_band, band) {
            continue;
        }
        let (mut gap, marker) = signed_gap(&shape.points, shape.circle, &points, None);
        if let Some(support) = target_support
            && let Some(end_gap) = track_end_gap(snapshot, support, sibling)
        {
            gap = gap.min(end_gap);
        }
        let required = if target_support.is_some() {
            SUPPORT_END_GAP_MM
        } else {
            snapshot.clearance
        };
        if let Some((deficit_mm, near)) = classify(gap, required, true) {
            hits.push(LiveInterference {
                target_id: lowered.target_id.clone(),
                blocker_id: sibling.id.clone(),
                kind: LiveBlockerKind::SiblingGasket,
                deficit_mm,
                near,
                marker_pose: MarkerPose {
                    at: marker,
                    z: z_overlap_mid(shape.z_band, band),
                },
            });
        }
    }
    // The battery normally participates as a snapshot keepout; only fall back
    // to the sibling placement when no such keepout was built.
    if !matches!(target, DragTarget::Battery { .. })
        && !lowered.ignore_owners.iter().any(|id| id == "battery")
        && let Some(battery) = &snapshot.battery
        && !snapshot
            .keepouts
            .iter()
            .any(|entry| entry.kind == KeepoutKind::BatteryAndCable)
    {
        let band = (snapshot.pcb_bottom - battery.size.z, snapshot.pcb_bottom);
        if valid_band(band).is_some() && z_overlaps(shape.z_band, band) {
            let points = super::part_geometry::battery_keepout(battery, snapshot.clearance);
            if is_finite_polygon(&points) {
                let (gap, marker) = signed_gap(&shape.points, shape.circle, &points, None);
                if let Some((deficit_mm, near)) = classify(gap, 0.0, true) {
                    hits.push(LiveInterference {
                        target_id: lowered.target_id.clone(),
                        blocker_id: "battery".into(),
                        kind: LiveBlockerKind::Battery,
                        deficit_mm,
                        near,
                        marker_pose: MarkerPose {
                            at: marker,
                            z: z_overlap_mid(shape.z_band, band),
                        },
                    });
                }
            }
        }
    }
}

/// Evaluates one dragged target against `snapshot`. Sorted worst-first,
/// capped at `MAX_LIVE_HITS`. Empty vec means clear.
///
/// Non-finite or degenerate targets (NaN/inf pose, empty footprint,
/// zero-length track geometry) return an empty vec without panicking.
pub fn evaluate_drag(
    snapshot: &LiveClearanceSnapshot,
    target: &DragTarget,
) -> Vec<LiveInterference> {
    evaluate(snapshot, target, &[])
}

fn evaluate(
    snapshot: &LiveClearanceSnapshot,
    target: &DragTarget,
    extra_ignore: &[String],
) -> Vec<LiveInterference> {
    let Some(mut lowered) = lower(snapshot, target) else {
        return Vec::new();
    };
    lowered.ignore_owners.extend(extra_ignore.iter().cloned());
    let mut hits = Vec::new();
    check_keepouts(snapshot, &lowered, &mut hits);
    check_walls(snapshot, &lowered, target, &mut hits);
    check_siblings(snapshot, &lowered, target, &mut hits);
    hits.retain(|hit| hit.deficit_mm.is_finite() && finite_point(hit.marker_pose.at));
    hits.sort_by(|a, b| {
        b.deficit_mm
            .total_cmp(&a.deficit_mm)
            .then_with(|| a.blocker_id.cmp(&b.blocker_id))
            .then_with(|| a.target_id.cmp(&b.target_id))
    });
    let mut deduped: Vec<LiveInterference> = Vec::with_capacity(hits.len());
    for hit in hits {
        if !deduped.iter().any(|kept: &LiveInterference| {
            kept.target_id == hit.target_id
                && kept.blocker_id == hit.blocker_id
                && kept.kind == hit.kind
        }) {
            deduped.push(hit);
        }
    }
    deduped.truncate(MAX_LIVE_HITS);
    deduped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{
        assert_close, assert_point, configuration, generator_definition, opening, part_at,
        rectangle, rigid_configuration, switch_document,
    };
    use serde_json::json;

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2 { x, y }
    }

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Vec2> {
        crate::geometry2d::rect_corners(v(x0, y0), v(x1, y1)).to_vec()
    }

    fn keepout(
        owner: &str,
        kind: KeepoutKind,
        points: Vec<Vec2>,
        z: (f64, f64),
    ) -> SnapshotKeepout {
        SnapshotKeepout {
            bounds: points_bounds(&points),
            owner: owner.into(),
            kind,
            points,
            circle: None,
            z_range: z,
            courtyard_only: false,
        }
    }

    fn base_snapshot() -> LiveClearanceSnapshot {
        LiveClearanceSnapshot {
            base_rings: vec![rectangle(0.0, 0.0, 100.0, 60.0)],
            outer: vec![rectangle(0.0, 0.0, 100.0, 60.0)],
            clearance: 0.5,
            minimum_wall: 2.05,
            settings_tolerance: 0.05,
            pcb_bottom: -1.6,
            plate_bottom: 3.5,
            suspension_top: 3.5,
            stack_range: (-6.0, 6.5),
            ..LiveClearanceSnapshot::default()
        }
    }

    fn support(id: &str, at: Vec2) -> MechanicalGasketSupport {
        MechanicalGasketSupport {
            fit_error: None,
            placement: None,
            id: id.into(),
            region_id: "r".into(),
            outline_key: "k".into(),
            anchor: 0.0,
            at,
            tangent: v(1.0, 0.0),
            normal: v(0.0, 1.0),
            length: 10.0,
            width: 3.0,
            z: 1.8,
            thickness: 1.7,
            pair_id: None,
            mirror_axis: None,
            unlinked: false,
        }
    }

    fn boss(id: &str, at: Vec2, boss_diameter: f64) -> Mount {
        Mount {
            id: id.into(),
            at,
            kind: MountKind::Boss,
            hole_diameter: 2.2,
            boss_diameter: Some(boss_diameter),
            height: None,
        }
    }

    fn component(part_id: &str, footprint: Vec<Vec2>, z: (f64, f64)) -> DragTarget {
        DragTarget::Component {
            part_id: part_id.into(),
            footprint,
            z,
        }
    }

    #[test]
    fn keepout_kinds_map_to_named_blockers_and_clear_poses_are_empty() {
        for (kind, expected) in [
            (KeepoutKind::SwitchCutout, LiveBlockerKind::Switch),
            (KeepoutKind::SwitchHousing, LiveBlockerKind::Switch),
            (KeepoutKind::HotswapSocket, LiveBlockerKind::HotswapSocket),
            (KeepoutKind::ComponentBody, LiveBlockerKind::Component),
            (KeepoutKind::ModuleVolume, LiveBlockerKind::Component),
            (KeepoutKind::Stabilizer, LiveBlockerKind::Stabilizer),
            (KeepoutKind::BatteryAndCable, LiveBlockerKind::Battery),
            (KeepoutKind::PortAccessCorridor, LiveBlockerKind::Port),
            (KeepoutKind::KeycapEnvelope, LiveBlockerKind::KeycapEnvelope),
            (KeepoutKind::ExistingHardware, LiveBlockerKind::Component),
        ] {
            let mut snapshot = base_snapshot();
            snapshot.keepouts = vec![keepout(
                "blocker-1",
                kind,
                rect(48.0, 27.0, 60.0, 40.0),
                (0.0, 2.0),
            )];
            let hits = evaluate_drag(
                &snapshot,
                &component("dragged", rect(45.0, 25.0, 55.0, 35.0), (0.5, 1.5)),
            );
            assert_eq!(hits.len(), 1, "{kind:?}");
            assert_eq!(hits[0].kind, expected, "{kind:?}");
            assert_eq!(hits[0].blocker_id, "blocker-1");
            assert_eq!(hits[0].target_id, "dragged");
            assert!(hits[0].deficit_mm > 0.0 && !hits[0].near, "{kind:?}");
        }
        let mut snapshot = base_snapshot();
        snapshot.keepouts = vec![keepout(
            "far",
            KeepoutKind::SwitchHousing,
            rect(80.0, 40.0, 90.0, 50.0),
            (0.0, 2.0),
        )];
        assert!(
            evaluate_drag(
                &snapshot,
                &component("dragged", rect(45.0, 25.0, 55.0, 35.0), (0.5, 1.5))
            )
            .is_empty()
        );
        // Mount-owned hardware is reported by the sibling group, not twice.
        let mut snapshot = base_snapshot();
        snapshot.mounts = vec![(
            boss("m9", v(90.0, 50.0), 5.0),
            MechanicalMountCollection::Suspension,
        )];
        snapshot.keepouts = vec![keepout(
            "m9",
            KeepoutKind::ExistingHardware,
            rect(48.0, 27.0, 60.0, 40.0),
            (0.0, 2.0),
        )];
        assert!(
            evaluate_drag(
                &snapshot,
                &component("dragged", rect(45.0, 25.0, 55.0, 35.0), (0.5, 1.5))
            )
            .iter()
            .all(|hit| hit.blocker_id != "m9")
        );
    }

    #[test]
    fn z_disjoint_and_self_or_pair_poses_produce_no_hits() {
        for z in [(4.0, 5.0), (1.5, 3.0), (-3.0, 0.5)] {
            let mut snapshot = base_snapshot();
            snapshot.keepouts = vec![keepout(
                "sw1",
                KeepoutKind::SwitchHousing,
                rect(48.0, 27.0, 60.0, 40.0),
                z,
            )];
            assert!(
                evaluate_drag(
                    &snapshot,
                    &component("dragged", rect(45.0, 25.0, 55.0, 35.0), (0.5, 1.5))
                )
                .is_empty(),
                "{z:?}"
            );
        }
        let mut snapshot = base_snapshot();
        snapshot.keepouts = vec![keepout(
            "p1",
            KeepoutKind::ComponentBody,
            rect(48.0, 27.0, 60.0, 40.0),
            (0.0, 2.0),
        )];
        assert!(
            evaluate_drag(
                &snapshot,
                &component("p1", rect(45.0, 25.0, 55.0, 35.0), (0.5, 1.5))
            )
            .is_empty()
        );

        let mut snapshot = base_snapshot();
        let own = boss("m1", v(50.0, 30.0), 5.0);
        snapshot.mounts = vec![(own.clone(), MechanicalMountCollection::Suspension)];
        assert!(
            evaluate_drag(
                &snapshot,
                &DragTarget::Mount {
                    mount: own,
                    collection: MechanicalMountCollection::Suspension,
                }
            )
            .is_empty()
        );

        let mut snapshot = base_snapshot();
        let mut dragged = support("s1", v(50.0, 30.0));
        dragged.pair_id = Some("s2".into());
        let mut pair = support("s2", v(50.0, 30.0));
        pair.pair_id = Some("s1".into());
        snapshot.supports = vec![dragged.clone(), pair];
        assert!(
            evaluate_drag(&snapshot, &DragTarget::GasketSupport { support: dragged }).is_empty()
        );
    }

    #[test]
    fn circle_deficits_are_exact_and_courtyard_shortfalls_stay_amber() {
        let mut snapshot = base_snapshot();
        let mut housing = keepout(
            "sw1",
            KeepoutKind::SwitchHousing,
            regular_polygon(v(50.0, 30.0), 3.0, 3.0, 32, true),
            (-6.0, 6.5),
        );
        housing.circle = Some((v(50.0, 30.0), 3.0));
        snapshot.keepouts = vec![housing];
        let hits = evaluate_drag(
            &snapshot,
            &DragTarget::Mount {
                mount: boss("m1", v(54.0, 30.0), 4.0),
                collection: MechanicalMountCollection::Suspension,
            },
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].kind, LiveBlockerKind::Switch);
        assert_close(hits[0].deficit_mm, 1.5);
        assert_point(hits[0].marker_pose.at, v(52.5, 30.0));
        let hits = evaluate_drag(
            &snapshot,
            &DragTarget::Mount {
                mount: boss("m1", v(55.25, 30.0), 4.0),
                collection: MechanicalMountCollection::Suspension,
            },
        );
        assert_eq!(hits.len(), 1);
        assert_close(hits[0].deficit_mm, 0.25);
        assert!(!hits[0].near);
        assert!(
            evaluate_drag(
                &snapshot,
                &DragTarget::Mount {
                    mount: boss("m1", v(56.0, 30.0), 4.0),
                    collection: MechanicalMountCollection::Suspension,
                }
            )
            .is_empty()
        );

        for (courtyard_only, footprint, expected_deficit, expected_near) in [
            (true, rect(44.75, 27.0, 49.75, 33.0), -0.25, true),
            (true, rect(46.0, 27.0, 51.0, 33.0), 1.5, false),
            (false, rect(44.75, 27.0, 49.75, 33.0), 0.25, false),
        ] {
            let mut snapshot = base_snapshot();
            let mut entry = keepout(
                "mcu",
                KeepoutKind::ComponentBody,
                rect(50.0, 25.0, 60.0, 35.0),
                (0.0, 2.0),
            );
            entry.courtyard_only = courtyard_only;
            snapshot.keepouts = vec![entry];
            let hits = evaluate_drag(&snapshot, &component("dragged", footprint, (0.5, 1.5)));
            assert_eq!(hits.len(), 1, "courtyard_only={courtyard_only}");
            assert_eq!(hits[0].kind, LiveBlockerKind::Component);
            assert_close(hits[0].deficit_mm, expected_deficit);
            assert_eq!(hits[0].near, expected_near);
        }
    }

    #[test]
    fn walls_corners_and_holes_report_case_wall_hits() {
        let snapshot = base_snapshot();
        for (footprint, expected_deficit, expected_near) in [
            (rect(96.0, 26.0, 101.0, 34.0), Some(1.5), false),
            (rect(97.0, 57.0, 102.0, 62.0), None, false),
            (rect(94.5, 27.0, 99.7, 33.0), Some(-0.3), true),
        ] {
            let hits = evaluate_drag(&snapshot, &component("dragged", footprint, (0.5, 1.5)));
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].kind, LiveBlockerKind::CaseWall);
            assert_eq!(hits[0].blocker_id, "case-wall");
            assert_eq!(hits[0].near, expected_near);
            if let Some(deficit) = expected_deficit {
                assert_close(hits[0].deficit_mm, deficit);
            } else {
                assert!(hits[0].deficit_mm > 0.0);
            }
        }
        let mut snapshot = base_snapshot();
        snapshot.holes = vec![rect(40.0, 20.0, 50.0, 30.0)];
        let hits = evaluate_drag(
            &snapshot,
            &component("dragged", rect(45.0, 23.0, 55.0, 28.0), (0.5, 1.5)),
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].kind, LiveBlockerKind::CaseWall);
        assert_eq!(hits[0].blocker_id, "case-hole");
        assert!(hits[0].deficit_mm > 0.0);

        let snapshot = base_snapshot();
        // Boss edge 1.5 mm inside the outer wall clears the placement setback
        // (0.5): the boss radius already carries the radial wall, so no
        // further wall margin is owed (previously double-counted as amber).
        assert!(
            evaluate_drag(
                &snapshot,
                &DragTarget::Mount {
                    mount: boss("m1", v(96.0, 30.0), 5.0),
                    collection: MechanicalMountCollection::Suspension,
                },
            )
            .is_empty()
        );
        let hits = evaluate_drag(
            &snapshot,
            &DragTarget::Mount {
                mount: boss("m1", v(97.2, 30.0), 5.0),
                collection: MechanicalMountCollection::Suspension,
            },
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].kind, LiveBlockerKind::CaseWall);
        assert_close(hits[0].deficit_mm, -0.3);
        assert!(hits[0].near);
        let hits = evaluate_drag(
            &snapshot,
            &DragTarget::Mount {
                mount: boss("m1", v(99.0, 30.0), 5.0),
                collection: MechanicalMountCollection::Suspension,
            },
        );
        assert_eq!(hits.len(), 1);
        assert!(hits[0].deficit_mm > 0.0 && !hits[0].near);
    }

    #[test]
    fn siblings_cover_mounts_supports_tracks_and_tabs() {
        let mut snapshot = base_snapshot();
        snapshot.mounts = vec![(
            boss("m2", v(50.0, 30.0), 5.0),
            MechanicalMountCollection::Suspension,
        )];
        for (at, expected_deficit, expected_near) in
            [(v(54.0, 30.0), 1.5, false), (v(55.25, 30.0), -0.25, true)]
        {
            let hits = evaluate_drag(
                &snapshot,
                &DragTarget::Mount {
                    mount: boss("m1", at, 5.0),
                    collection: MechanicalMountCollection::Closure,
                },
            );
            assert_eq!(hits.len(), 1, "{at:?}");
            assert_eq!(hits[0].kind, LiveBlockerKind::SiblingMount);
            assert_eq!(hits[0].blocker_id, "m2");
            assert_close(hits[0].deficit_mm, expected_deficit);
            assert_eq!(hits[0].near, expected_near);
        }
        let hits = evaluate_drag(
            &snapshot,
            &DragTarget::GasketTab {
                tab_id: "tab1".into(),
                outline: rect(48.0, 28.0, 58.0, 32.0),
                z: (0.0, 2.0),
            },
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].kind, LiveBlockerKind::SiblingMount);
        assert!(hits[0].deficit_mm > 0.0);

        let mut snapshot = base_snapshot();
        snapshot.supports = vec![support("s2", v(50.0, 30.0))];
        let hits = evaluate_drag(
            &snapshot,
            &DragTarget::GasketSupport {
                support: support("s1", v(51.0, 32.0)),
            },
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].kind, LiveBlockerKind::SiblingGasket);
        assert_eq!(hits[0].blocker_id, "s2");
        assert_close(hits[0].deficit_mm, 1.5);

        // On a shared track the along-track end gap governs, not the
        // diagonal rect distance.
        let mut snapshot = base_snapshot();
        snapshot.tracks = vec![MechanicalGasketTrack {
            region_id: "r".into(),
            start: v(0.0, 30.0),
            end: v(100.0, 30.0),
            start_anchor: 0.0,
            end_anchor: 1.0,
        }];
        let mut sibling = support("s2", v(60.0, 30.0));
        sibling.anchor = 0.6;
        snapshot.supports = vec![sibling];
        let mut dragged = support("s1", v(49.75, 33.4));
        dragged.anchor = 0.4975;
        let hits = evaluate_drag(&snapshot, &DragTarget::GasketSupport { support: dragged });
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].kind, LiveBlockerKind::SiblingGasket);
        assert_close(hits[0].deficit_mm, -0.25);
        assert!(hits[0].near);

        // Supports also block mounts (circle vs rect).
        let mut snapshot = base_snapshot();
        snapshot.supports = vec![support("s2", v(50.0, 30.0))];
        let hits = evaluate_drag(
            &snapshot,
            &DragTarget::Mount {
                mount: boss("m1", v(57.0, 30.0), 5.0),
                collection: MechanicalMountCollection::Suspension,
            },
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].kind, LiveBlockerKind::SiblingGasket);
        assert_close(hits[0].deficit_mm, 1.0);
    }

    #[test]
    fn travel_widening_tray_driver_and_battery_port_targets() {
        for z in [(3.4, 4.5), (0.9, 1.5)] {
            let mut snapshot = base_snapshot();
            snapshot.travel_down = 0.5;
            snapshot.travel_up = 0.4;
            snapshot.travel_tolerance = 0.1;
            snapshot.keepouts = vec![keepout(
                "mcu",
                KeepoutKind::ComponentBody,
                rect(48.0, 28.0, 52.0, 32.0),
                z,
            )];
            let mut dragged = support("s1", v(50.0, 30.0));
            dragged.z = 2.0;
            dragged.thickness = 1.0;
            let hits = evaluate_drag(
                &snapshot,
                &DragTarget::GasketSupport {
                    support: dragged.clone(),
                },
            );
            assert_eq!(hits.len(), 1, "{z:?}");
            assert_eq!(hits[0].kind, LiveBlockerKind::Component);
            snapshot.travel_down = 0.0;
            snapshot.travel_up = 0.0;
            snapshot.travel_tolerance = 0.0;
            assert!(
                evaluate_drag(&snapshot, &DragTarget::GasketSupport { support: dragged })
                    .is_empty(),
                "{z:?}"
            );
        }

        let mut snapshot = base_snapshot();
        snapshot.tray_driver_radius = Some(2.0);
        snapshot.suspension_top = snapshot.pcb_bottom;
        let mut housing = keepout(
            "sw1",
            KeepoutKind::SwitchHousing,
            regular_polygon(v(50.0, 30.0), 3.0, 3.0, 32, true),
            (0.0, 5.0),
        );
        housing.circle = Some((v(50.0, 30.0), 3.0));
        snapshot.keepouts = vec![housing];
        let mut standoff = boss("m1", v(54.0, 30.0), 5.0);
        standoff.height = Some(4.0);
        let hits = evaluate_drag(
            &snapshot,
            &DragTarget::Mount {
                mount: standoff.clone(),
                collection: MechanicalMountCollection::Suspension,
            },
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].kind, LiveBlockerKind::Switch);
        assert_close(hits[0].deficit_mm, 1.0);
        snapshot.keepouts[0].kind = KeepoutKind::KeycapEnvelope;
        assert!(
            evaluate_drag(
                &snapshot,
                &DragTarget::Mount {
                    mount: standoff,
                    collection: MechanicalMountCollection::Suspension,
                }
            )
            .is_empty()
        );

        let mut snapshot = base_snapshot();
        snapshot.keepouts = vec![
            keepout(
                "battery",
                KeepoutKind::BatteryAndCable,
                rect(40.0, 25.0, 62.0, 35.0),
                (-6.6, -1.6),
            ),
            keepout(
                "sw1",
                KeepoutKind::SwitchHousing,
                rect(45.0, 27.0, 55.0, 33.0),
                (-4.0, -2.0),
            ),
        ];
        let hits = evaluate_drag(
            &snapshot,
            &DragTarget::Battery {
                battery: MechanicalBattery {
                    cable_width: Some(2.0),
                    size: Vec3 {
                        x: 20.0,
                        y: 10.0,
                        z: 5.0,
                    },
                    at: v(50.0, 30.0),
                    cable_exit: v(62.0, 30.0),
                },
            },
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].target_id, "battery");
        assert_eq!(hits[0].kind, LiveBlockerKind::Switch);

        let mut snapshot = base_snapshot();
        snapshot.keepouts = vec![keepout(
            "mcu",
            KeepoutKind::ComponentBody,
            rect(48.0, 27.0, 60.0, 40.0),
            (0.0, 2.0),
        )];
        let hits = evaluate_drag(
            &snapshot,
            &DragTarget::Port {
                opening_id: "usb".into(),
                points: rect(45.0, 25.0, 55.0, 35.0),
                z: (0.5, 1.5),
            },
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].target_id, "usb");
        assert_eq!(hits[0].kind, LiveBlockerKind::Component);
    }

    #[test]
    fn degenerate_targets_return_empty_and_hits_sort_worst_first_capped() {
        let mut snapshot = base_snapshot();
        snapshot.keepouts = vec![keepout(
            "everywhere",
            KeepoutKind::SwitchHousing,
            rect(0.0, 0.0, 100.0, 60.0),
            (-6.0, 6.5),
        )];
        let mut zero_tangent = support("s1", v(50.0, 30.0));
        zero_tangent.tangent = v(0.0, 0.0);
        let mut zero_thickness = support("s1", v(50.0, 30.0));
        zero_thickness.thickness = 0.0;
        for target in [
            component("p1", vec![], (0.0, 1.0)),
            component("p1", vec![v(0.0, 0.0), v(1.0, 1.0)], (0.0, 1.0)),
            component("p1", rect(f64::NAN, 0.0, 10.0, 10.0), (0.0, 1.0)),
            component("p1", rect(40.0, 20.0, 50.0, 30.0), (1.0, 1.0)),
            component("p1", rect(40.0, 20.0, 50.0, 30.0), (2.0, 1.0)),
            component("p1", rect(40.0, 20.0, 50.0, 30.0), (f64::NAN, 1.0)),
            DragTarget::Mount {
                mount: boss("m1", v(f64::INFINITY, 30.0), 5.0),
                collection: MechanicalMountCollection::Suspension,
            },
            DragTarget::Mount {
                mount: boss("m1", v(50.0, 30.0), f64::NAN),
                collection: MechanicalMountCollection::Suspension,
            },
            DragTarget::GasketSupport {
                support: zero_tangent,
            },
            DragTarget::GasketSupport {
                support: zero_thickness,
            },
            DragTarget::GasketSupport {
                support: support("s1", v(f64::NAN, 30.0)),
            },
            DragTarget::GasketTab {
                tab_id: "t1".into(),
                outline: vec![],
                z: (0.0, 1.0),
            },
            DragTarget::Port {
                opening_id: "usb".into(),
                points: rect(40.0, 20.0, 50.0, 30.0),
                z: (f64::INFINITY, 5.0),
            },
            DragTarget::Battery {
                battery: MechanicalBattery {
                    cable_width: None,
                    size: Vec3 {
                        x: 20.0,
                        y: 10.0,
                        z: 0.0,
                    },
                    at: v(50.0, 30.0),
                    cable_exit: v(62.0, 30.0),
                },
            },
        ] {
            assert!(evaluate_drag(&snapshot, &target).is_empty(), "{target:?}");
        }
        assert!(
            evaluate_drag(
                &LiveClearanceSnapshot::default(),
                &component("p1", rect(40.0, 20.0, 50.0, 30.0), (0.0, 1.0))
            )
            .is_empty()
        );

        // Zero-length tracks fall back to rect distance without panicking.
        let mut snapshot = base_snapshot();
        snapshot.tracks = vec![MechanicalGasketTrack {
            region_id: "r".into(),
            start: v(50.0, 30.0),
            end: v(50.0, 30.0),
            start_anchor: 0.0,
            end_anchor: 1.0,
        }];
        snapshot.supports = vec![support("s2", v(50.0, 30.0))];
        assert!(
            !evaluate_drag(
                &snapshot,
                &DragTarget::GasketSupport {
                    support: support("s1", v(51.0, 32.0)),
                }
            )
            .is_empty()
        );

        let mut snapshot = base_snapshot();
        snapshot.keepouts = (0..10)
            .map(|index| {
                keepout(
                    &format!("k{index}"),
                    KeepoutKind::ComponentBody,
                    rect(55.0, 27.0, 65.0, 33.0),
                    (0.0, 2.0),
                )
            })
            .collect();
        let hits = evaluate_drag(
            &snapshot,
            &component("dragged", rect(50.0, 25.0, 60.0, 35.0), (0.5, 1.5)),
        );
        assert_eq!(hits.len(), MAX_LIVE_HITS);
        assert!(
            hits.windows(2)
                .all(|pair| pair[0].deficit_mm >= pair[1].deficit_mm)
        );
        assert_eq!(hits[0].blocker_id, "k0");
    }

    fn inputs_for(
        document: &ProjectDoc,
        config: &MechanicalConfiguration,
        contours: &[Contour],
    ) -> MechanicalInputs {
        MechanicalInputs {
            board_id: "board".into(),
            configuration: config.clone(),
            automatic: false,
            parts: document.parts.clone(),
            board_contours: contours.to_vec(),
            findings: Vec::new(),
            gasket_supports: Vec::new(),
        }
    }

    #[test]
    fn built_snapshot_reuses_compiler_keepouts_for_switch_socket_battery_and_port() {
        let contours = vec![rectangle(0.0, 0.0, 100.0, 60.0)];
        let mut config = configuration("board");
        config.battery = Some(MechanicalBattery {
            cable_width: Some(2.0),
            size: Vec3 {
                x: 20.0,
                y: 12.0,
                z: 5.0,
            },
            at: v(70.0, 45.0),
            cable_exit: v(84.0, 45.0),
        });
        config.openings = Some(vec![opening("port1")]);
        let mut document = switch_document(
            vec![part_at("sw1", "sw-def", 20.0, 20.0)],
            vec![generator_definition(
                "sw-def",
                "ceoloide/switch_mx",
                json!({}),
            )],
        );
        document.mechanical = Some(config.clone());
        let assembly = crate::mechanical::resolve(&document, &contours);
        let snapshot = build_live_snapshot(
            &document,
            &inputs_for(&document, &config, &contours),
            &assembly,
        );
        for kind in [
            KeepoutKind::SwitchHousing,
            KeepoutKind::HotswapSocket,
            KeepoutKind::BatteryAndCable,
            KeepoutKind::PortAccessCorridor,
        ] {
            assert!(
                snapshot.keepouts.iter().any(|entry| entry.kind == kind),
                "missing {kind:?}"
            );
        }
        let hits = evaluate_drag(
            &snapshot,
            &DragTarget::Mount {
                mount: boss("mx", v(20.0, 23.0), 5.0),
                collection: MechanicalMountCollection::Suspension,
            },
        );
        assert!(
            hits.iter()
                .any(|hit| hit.kind == LiveBlockerKind::HotswapSocket && hit.blocker_id == "sw1"),
            "{hits:?}"
        );
        let hits = evaluate_drag(
            &snapshot,
            &component("dragged", rect(65.0, 40.0, 75.0, 50.0), (-4.0, -2.0)),
        );
        assert!(
            hits.iter().any(|hit| hit.kind == LiveBlockerKind::Battery),
            "{hits:?}"
        );
        let hits = evaluate_drag(
            &snapshot,
            &component("dragged", rect(0.5, 0.5, 2.5, 2.0), (2.0, 3.0)),
        );
        assert!(
            hits.iter()
                .any(|hit| hit.kind == LiveBlockerKind::Port && hit.blocker_id == "port1"),
            "{hits:?}"
        );
        assert!(
            evaluate_drag(
                &snapshot,
                &DragTarget::Mount {
                    mount: boss("mx", v(90.0, 10.0), 5.0),
                    collection: MechanicalMountCollection::Suspension,
                }
            )
            .is_empty()
        );
    }

    #[test]
    fn flipped_half_snapshot_evaluates_in_the_mirrored_frame() {
        let contours = vec![rectangle(0.0, 0.0, 100.0, 60.0)];
        let config = configuration("board");
        let mut document = switch_document(
            vec![part_at("sw1", "sw-def", 20.0, 20.0)],
            vec![generator_definition(
                "sw-def",
                "ceoloide/switch_mx",
                json!({}),
            )],
        );
        document.mechanical = Some(config.clone());
        let mut flipped = document.clone();
        crate::mechanical::inputs::mirror_parts(&mut flipped.parts, &document, "board");
        let flipped_contours = crate::mechanical::inputs::mirror_contours(contours.clone());
        let assembly = crate::mechanical::resolve(&flipped, &flipped_contours);
        let snapshot = build_live_snapshot(
            &flipped,
            &inputs_for(&flipped, &config, &flipped_contours),
            &assembly,
        );
        let hits = evaluate_drag(
            &snapshot,
            &component("dragged", rect(-24.0, 16.0, -16.0, 24.0), (-4.0, -1.0)),
        );
        assert!(
            hits.iter()
                .any(|hit| hit.kind == LiveBlockerKind::Switch && hit.blocker_id == "sw1"),
            "{hits:?}"
        );
        let hits = evaluate_drag(
            &snapshot,
            &component("dragged", rect(16.0, 16.0, 24.0, 24.0), (-4.0, -1.0)),
        );
        assert!(
            hits.iter().all(|hit| hit.kind != LiveBlockerKind::Switch),
            "{hits:?}"
        );
    }

    fn case_error(assembly: &MechanicalAssembly) -> bool {
        assembly
            .diagnostics
            .iter()
            .any(|finding| finding.scope == Scope::Case && finding.severity == Severity::Error)
    }

    /// Parity (§5.1): sweeping a pinned gasket support in 1 mm steps, every
    /// red live hit must be flagged by the full compiler for the same pose.
    #[test]
    fn parity_gasket_red_hits_are_compiler_flagged() {
        let contours = vec![rectangle(0.0, 0.0, 80.0, 40.0)];
        let gasket_config = |supports: Vec<MechanicalGasketAnchor>| {
            let mut config = configuration("board");
            config.method = PlateMethod::Printed;
            config.mount = MechanicalMount::Gasket;
            config.gasket_travel = Some(0.2);
            let mut layout = crate::mechanical::default_gasket_layout();
            layout.supports = supports;
            config.gasket_layout = Some(layout);
            config.internal_gasket = Some(crate::mechanical::default_internal_gasket());
            config
        };
        let mut auto_document = switch_document(Vec::new(), Vec::new());
        auto_document.mechanical = Some(gasket_config(Vec::new()));
        let auto_assembly = crate::mechanical::resolve(&auto_document, &contours);
        assert!(
            !auto_assembly.generation_blocked,
            "{:?}",
            auto_assembly.diagnostics
        );
        let baseline = auto_assembly
            .gasket_supports
            .iter()
            .find(|support| support.normal.y > 0.9)
            .expect("top-edge support")
            .clone();
        assert!(baseline.fit_error.is_none(), "{baseline:?}");
        // Pin a short support so the sweep reaches clear poses; the
        // auto-sized baseline strip spans most of the top edge. The ±38 mm
        // extremes drive the pad into the compiled corner closures, which
        // the compiler flags through the support pocket.
        let pin = |anchor: f64| MechanicalGasketAnchor {
            length: Some(12.0),
            width: Some(baseline.width),
            placement: Some(GasketPlacement::User),
            id: baseline.id.clone(),
            region_id: baseline.region_id.clone(),
            outline_key: baseline.outline_key.clone(),
            anchor,
            unlinked: false,
        };
        let pinned_document = |anchor: f64| {
            let mut document = switch_document(
                vec![part_at("sw1", "sw-def", baseline.at.x, 32.0)],
                vec![generator_definition(
                    "sw-def",
                    "ceoloide/switch_mx",
                    json!({}),
                )],
            );
            document.mechanical = Some(gasket_config(vec![pin(anchor)]));
            document
        };
        // Snapshot from a fitting accepted pose (clear of the switch): a
        // generation-blocked base never compiles its gasket shells, so its
        // bottom contours would still be the pre-envelope frame.
        let base_document = pinned_document(baseline.anchor - 20.0 / 240.0);
        let base_config = base_document.mechanical.clone().expect("config");
        let base_assembly = crate::mechanical::resolve(&base_document, &contours);
        assert!(
            !base_assembly.generation_blocked,
            "snapshot base must compile: {:?}",
            base_assembly.diagnostics
        );
        let snapshot = build_live_snapshot(
            &base_document,
            &inputs_for(&base_document, &base_config, &contours),
            &base_assembly,
        );
        let step = 1.0 / 240.0;
        let mut red_count = 0;
        let mut clear_unflagged = false;
        let mut summary = Vec::new();
        for offset in -38..=38 {
            let document = pinned_document(baseline.anchor + f64::from(offset) * step);
            let assembly = crate::mechanical::resolve(&document, &contours);
            let resolved = assembly
                .gasket_supports
                .iter()
                .find(|support| support.id == baseline.id);
            let flagged = assembly.generation_blocked
                || case_error(&assembly)
                || resolved.is_some_and(|support| support.fit_error.is_some());
            let Some(resolved) = resolved else {
                assert!(flagged, "offset {offset}: support vanished unflagged");
                continue;
            };
            let hits = evaluate_drag(
                &snapshot,
                &DragTarget::GasketSupport {
                    support: resolved.clone(),
                },
            );
            let red = hits.iter().any(|hit| hit.deficit_mm > 0.0);
            if red {
                red_count += 1;
                assert!(
                    flagged,
                    "offset {offset}: red {hits:?} but compiler clean (fit={:?}, diagnostics={:?})",
                    resolved.fit_error, assembly.diagnostics
                );
            }
            if !red && resolved.fit_error.is_none() {
                clear_unflagged = true;
            }
            if offset == 38 || offset == -38 {
                assert!(red, "pad over the corner closure must be red: {hits:?}");
            }
            summary.push(format!(
                "k={offset} at=({:.1},{:.1}) len={:.1} red={red} fit={:?} hits={hits:?}",
                resolved.at.x, resolved.at.y, resolved.length, resolved.fit_error
            ));
        }
        assert!(red_count >= 1, "{}", summary.join("\n"));
        assert!(
            clear_unflagged,
            "sweep must reach a clear, fitting pose\n{}",
            summary.join("\n")
        );
    }

    /// Parity (§5.1): sweeping a suspension mount in 1 mm steps across a
    /// sibling mount and the battery envelope, every red live hit must be
    /// flagged by the full compiler for the same pose.
    #[test]
    fn parity_mount_red_hits_are_compiler_flagged() {
        let contours = vec![rectangle(0.0, 0.0, 80.0, 40.0)];
        let make_document = |x: f64| {
            let mut config = rigid_configuration("board");
            config.mounts = vec![boss("m1", v(x, 20.0), 5.0), boss("m2", v(40.0, 20.0), 5.0)];
            config.battery = Some(MechanicalBattery {
                cable_width: Some(2.0),
                size: Vec3 {
                    x: 24.0,
                    y: 16.0,
                    z: 5.0,
                },
                at: v(60.0, 20.0),
                cable_exit: v(74.0, 20.0),
            });
            let mut document = switch_document(Vec::new(), Vec::new());
            document.mechanical = Some(config);
            document
        };
        let flagged =
            |assembly: &MechanicalAssembly| assembly.generation_blocked || case_error(assembly);
        let base_document = make_document(10.0);
        let base_config = base_document.mechanical.clone().expect("config");
        let base_assembly = crate::mechanical::resolve(&base_document, &contours);
        assert!(
            !flagged(&base_assembly),
            "baseline must be clean: {:?}",
            base_assembly.diagnostics
        );
        let snapshot = build_live_snapshot(
            &base_document,
            &inputs_for(&base_document, &base_config, &contours),
            &base_assembly,
        );
        let mut red_count = 0;
        let mut clear_count = 0;
        for step in 3..=77 {
            let x = f64::from(step);
            let assembly = crate::mechanical::resolve(&make_document(x), &contours);
            let hits = evaluate_drag(
                &snapshot,
                &DragTarget::Mount {
                    mount: boss("m1", v(x, 20.0), 5.0),
                    collection: MechanicalMountCollection::Suspension,
                },
            );
            if hits.iter().any(|hit| hit.deficit_mm > 0.0) {
                red_count += 1;
                assert!(
                    flagged(&assembly),
                    "x={x}: red {hits:?} but compiler clean (diagnostics={:?})",
                    assembly.diagnostics
                );
            } else {
                clear_count += 1;
            }
        }
        assert!(red_count >= 5, "red_count={red_count}");
        assert!(clear_count >= 5, "clear_count={clear_count}");
    }

    #[test]
    fn gasket_pad_polygon_matches_compiled_pad_and_upper_band() {
        let contours = vec![rectangle(0.0, 0.0, 80.0, 40.0)];
        let mut config = configuration("board");
        config.method = PlateMethod::Printed;
        config.mount = MechanicalMount::Gasket;
        config.gasket_travel = Some(0.2);
        config.gasket_layout = Some(crate::mechanical::default_gasket_layout());
        config.internal_gasket = Some(crate::mechanical::default_internal_gasket());
        let mut document = switch_document(Vec::new(), Vec::new());
        document.mechanical = Some(config.clone());
        let assembly = crate::mechanical::resolve(&document, &contours);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let snapshot = build_live_snapshot(
            &document,
            &inputs_for(&document, &config, &contours),
            &assembly,
        );
        // `env.pad_inner` recovered from the compiled pads (top-edge anchor
        // at y=40 seats its pad at y=40.75).
        assert_close(snapshot.gasket_pad_inner_offset(), 0.75);
        let support = assembly
            .gasket_supports
            .iter()
            .find(|s| s.normal.y > 0.9)
            .expect("top-edge support");
        let live = support_points(&snapshot, support).expect("pad footprint");
        let compiled = assembly
            .case
            .bodies
            .iter()
            .find(|b| b.body.id == format!("gasket:{}:lower", support.id))
            .expect("compiled lower pad")
            .contours[0]
            .points
            .clone();
        assert_eq!(live, compiled);
        assert!(live.iter().all(|p| p.y > support.at.y));
        let (z_min, z_max) = snapshot
            .gasket_pad_upper_z(support)
            .expect("upper pad band");
        assert_close(z_min, 5.0);
        assert_close(z_max, 6.7);
        // Walls are the compiled gasket envelope (bottom body contours), far
        // outside the naive wall+clearance frame.
        let bottom = assembly
            .case
            .bodies
            .iter()
            .find(|b| b.body.id == "bottom")
            .expect("bottom body");
        assert_eq!(snapshot.outer, bottom.contours);
        let (min, _) = points_bounds(&snapshot.outer[0].points);
        assert!(min.x < -5.0, "envelope outer offset, got {min:?}");
        for mount in &assembly.suggested_mounts {
            assert!(
                snapshot
                    .mounts
                    .iter()
                    .any(|(m, c)| { m.id == mount.id && *c == MechanicalMountCollection::Closure }),
                "missing gasket closure {}",
                mount.id
            );
        }
    }
    /// Parity: sweeping a mount into the case wall and around the corner,
    /// every red live hit must be flagged by the full compiler for the
    /// same pose (amber exempt).
    #[test]
    fn parity_wall_and_corner_red_hits_are_compiler_flagged() {
        let contours = vec![rectangle(0.0, 0.0, 80.0, 40.0)];
        let make_document = |at: Vec2| {
            let mut config = rigid_configuration("board");
            config.mounts = vec![boss("m1", at, 5.0)];
            let mut document = switch_document(Vec::new(), Vec::new());
            document.mechanical = Some(config);
            document
        };
        let flagged =
            |assembly: &MechanicalAssembly| assembly.generation_blocked || case_error(assembly);
        let base_document = make_document(v(10.0, 20.0));
        let base_config = base_document.mechanical.clone().expect("config");
        let base_assembly = crate::mechanical::resolve(&base_document, &contours);
        assert!(
            !flagged(&base_assembly),
            "baseline must be clean: {:?}",
            base_assembly.diagnostics
        );
        let snapshot = build_live_snapshot(
            &base_document,
            &inputs_for(&base_document, &base_config, &contours),
            &base_assembly,
        );
        let mut poses: Vec<Vec2> = (70..=86).map(|x| v(f64::from(x), 20.0)).collect();
        poses.extend((0..=12).map(|t| v(72.0 + f64::from(t), 32.0 + f64::from(t))));
        let mut red_count = 0;
        let mut clear_count = 0;
        for at in poses {
            let assembly = crate::mechanical::resolve(&make_document(at), &contours);
            let hits = evaluate_drag(
                &snapshot,
                &DragTarget::Mount {
                    mount: boss("m1", at, 5.0),
                    collection: MechanicalMountCollection::Suspension,
                },
            );
            if hits.iter().any(|hit| hit.deficit_mm > 0.0) {
                red_count += 1;
                assert!(
                    flagged(&assembly),
                    "at={at:?}: red {hits:?} but compiler clean ({:?})",
                    assembly
                        .diagnostics
                        .iter()
                        .map(|d| d.id.clone())
                        .collect::<Vec<_>>()
                );
            } else {
                clear_count += 1;
            }
        }
        assert!(red_count >= 3, "red_count={red_count}");
        assert!(clear_count >= 3, "clear_count={clear_count}");
    }
    #[test]
    fn built_snapshot_adopts_auto_closure_mounts_as_siblings() {
        let contours = vec![rectangle(0.0, 0.0, 80.0, 40.0)];
        let make_document = |closure_mounts: Option<Vec<Mount>>| {
            let mut config = rigid_configuration("board");
            config.closure_mounts = closure_mounts;
            config.mounts = vec![];
            let parts = (0..6)
                .map(|i| part_at(&format!("sw{i}"), "sw-def", 15.0 + 10.0 * i as f64, 20.0))
                .collect();
            let mut document = switch_document(
                parts,
                vec![generator_definition(
                    "sw-def",
                    "ceoloide/switch_mx",
                    json!({}),
                )],
            );
            document.mechanical = Some(config);
            document
        };
        let base_document = make_document(None);
        let base_config = base_document.mechanical.clone().expect("config");
        assert!(base_config.closure_mounts.is_none());
        let assembly = crate::mechanical::resolve(&base_document, &contours);
        assert!(
            assembly.suggested_mounts.len() >= 2,
            "{:?}",
            assembly.suggested_mounts
        );
        let snapshot = build_live_snapshot(
            &base_document,
            &inputs_for(&base_document, &base_config, &contours),
            &assembly,
        );
        for mount in &assembly.suggested_mounts {
            assert!(
                snapshot
                    .mounts
                    .iter()
                    .any(|(m, c)| { m.id == mount.id && *c == MechanicalMountCollection::Closure }),
                "missing auto closure {}",
                mount.id
            );
        }
        let first = assembly.suggested_mounts[0].clone();
        let second = assembly.suggested_mounts[1].clone();
        let mut dragged = first.clone();
        dragged.at = second.at;
        let hits = evaluate_drag(
            &snapshot,
            &DragTarget::Mount {
                mount: dragged,
                collection: MechanicalMountCollection::Closure,
            },
        );
        assert!(
            hits.iter().any(|hit| {
                hit.kind == LiveBlockerKind::SiblingMount
                    && hit.blocker_id == second.id
                    && hit.deficit_mm > 0.0
            }),
            "{hits:?}"
        );
        // The same pose committed as explicit closures is compiler-flagged.
        let mut committed = assembly.suggested_mounts.clone();
        committed[0].at = second.at;
        let committed_assembly =
            crate::mechanical::resolve(&make_document(Some(committed)), &contours);
        assert!(
            committed_assembly.generation_blocked || case_error(&committed_assembly),
            "compiler clean for overlapping closures: {:?}",
            committed_assembly
                .diagnostics
                .iter()
                .map(|d| d.id.clone())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn signed_gap_never_clears_overlapping_aligned_rectangles() {
        let square = rect(0.0, 0.0, 10.0, 10.0);
        for (other, expected) in [
            (rect(2.0, 2.0, 4.0, 4.0), Some(-2.0)),
            (rect(0.0, 0.0, 10.0, 5.0), Some(-2.5)),
            (rect(5.0, 5.0, 15.0, 15.0), Some(-5.0)),
            (rect(0.0, 0.0, 10.0, 10.0), Some(-5.0)),
            (rect(10.0, 0.0, 20.0, 10.0), Some(0.0)),
            (rect(10.0, 10.0, 20.0, 20.0), Some(0.0)),
            (rect(12.0, 0.0, 20.0, 10.0), Some(2.0)),
            (rect(5.0, 0.0, 15.0, 10.0), None),
        ] {
            let (gap, marker) = signed_gap(&square, None, &other, None);
            assert!(finite_point(marker), "{other:?}");
            match expected {
                Some(expected) => assert_close(gap, expected),
                None => assert!(gap < 0.0 && gap > -0.01, "gap={gap}"),
            }
            if overlaps(&square, &other) {
                assert!(gap < 0.0, "overlapping {other:?} read gap={gap}");
            }
        }
        // Through `evaluate_drag` against a zero-required clearance keepout
        // (the battery envelope already carries its margin): a shared-edge
        // overlap must be red, never clear; merely touching stays clear.
        let mut snapshot = base_snapshot();
        snapshot.keepouts = vec![keepout(
            "battery",
            KeepoutKind::BatteryAndCable,
            rect(50.0, 25.0, 60.0, 35.0),
            (-6.0, 6.5),
        )];
        let hits = evaluate_drag(
            &snapshot,
            &component("dragged", rect(45.0, 25.0, 55.0, 35.0), (0.5, 1.5)),
        );
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].kind, LiveBlockerKind::Battery);
        assert!(hits[0].deficit_mm > 0.0 && !hits[0].near);
        assert!(
            evaluate_drag(
                &snapshot,
                &component("dragged", rect(40.0, 25.0, 50.0, 35.0), (0.5, 1.5))
            )
            .is_empty()
        );
    }

    #[test]
    fn evaluate_drag_ignoring_skips_co_dragged_siblings() {
        let mut snapshot = base_snapshot();
        snapshot.keepouts = vec![keepout(
            "p2",
            KeepoutKind::ComponentBody,
            rect(48.0, 27.0, 60.0, 40.0),
            (0.0, 2.0),
        )];
        let target = component("p1", rect(45.0, 25.0, 55.0, 35.0), (0.5, 1.5));
        assert!(
            evaluate_drag(&snapshot, &target)
                .iter()
                .any(|hit| hit.blocker_id == "p2")
        );
        assert!(
            snapshot
                .evaluate_drag_ignoring(&target, &["p2".into()])
                .is_empty()
        );

        let mut snapshot = base_snapshot();
        snapshot.mounts = vec![(
            boss("m2", v(50.0, 30.0), 5.0),
            MechanicalMountCollection::Suspension,
        )];
        let target = DragTarget::Mount {
            mount: boss("m1", v(54.0, 30.0), 5.0),
            collection: MechanicalMountCollection::Suspension,
        };
        assert!(
            evaluate_drag(&snapshot, &target)
                .iter()
                .any(|hit| hit.blocker_id == "m2")
        );
        assert!(
            snapshot
                .evaluate_drag_ignoring(&target, &["m2".into()])
                .is_empty()
        );

        let mut snapshot = base_snapshot();
        snapshot.supports = vec![support("s2", v(50.0, 30.0))];
        let target = DragTarget::GasketSupport {
            support: support("s1", v(51.0, 32.0)),
        };
        assert!(
            evaluate_drag(&snapshot, &target)
                .iter()
                .any(|hit| hit.blocker_id == "s2")
        );
        assert!(
            snapshot
                .evaluate_drag_ignoring(&target, &["s2".into()])
                .is_empty()
        );
        assert!(
            !snapshot
                .evaluate_drag_ignoring(&target, &["nope".into()])
                .is_empty()
        );
    }
}
