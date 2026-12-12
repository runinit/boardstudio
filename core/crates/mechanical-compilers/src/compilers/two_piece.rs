//! Two-piece enclosure geometry shared by the plate mounting architectures.

use super::exact_lowering::{FilletOps, has_arcs};
use super::mounts;
use super::shared::{
    ArchitectureCompiler, CompileContext, CompiledEnclosure, PlateMount, apply_opening_allowance,
    clip_z, closure_joint, cnc_body_contours, difference, enclosure_openings, intersection,
    profile_overlay, push_issue, push_opening, suspension_joint,
};
use crate::geometry::{BooleanOverlayRule, part_to_world};
use crate::geometry2d::{
    add, centered_rect, convex_hull, distance, inside_outline, points_bounds, regular_polygon,
    same_ring, scale, sub,
};
use crate::mechanical::{
    clearance::overlaps_pcb,
    dfm, joints,
    keepouts::{KeepoutKind, edge_distance},
    placement, ports,
    profiles::{is_switch_position, plate_case_ir},
    stack,
    types::expanded_outline,
};
use crate::model::*;

pub(super) use super::exact_lowering::{
    MountShellSpan, lower_legacy_features_to_ops, lower_mounts_to_ops, profile_extrusions,
};

pub(super) struct TwoPieceCompiler {
    pub(super) spec: TwoPieceSpec,
}

impl ArchitectureCompiler for TwoPieceCompiler {
    #[cfg(test)]
    fn name(&self) -> &'static str {
        "two-piece"
    }

    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure {
        build_two_piece(ctx, &self.spec, PlateMount::Separate)
    }
}

pub(super) fn outer_rings(contours: &[Contour]) -> Vec<Contour> {
    contours.iter().filter(|ring| !ring.hole).cloned().collect()
}

pub(super) fn inset_windows(
    outer: &[Contour],
    inset: f64,
    id: &str,
) -> Result<Vec<Contour>, String> {
    let mut windows = Vec::new();
    for ring in outer {
        windows.extend(
            crate::case::offset_polygon(&ring.points, -inset, id)?
                .into_iter()
                .map(solid_contour),
        );
    }
    if windows.is_empty() {
        return Err(format!("The wall inset leaves no opening in '{id}'."));
    }
    Ok(windows)
}

/// Net signed area of a contour set (solids positive, holes negative).
fn contours_area(contours: &[Contour]) -> f64 {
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

/// Windows are already clipped to the interior. Keep the shared exterior coordinates
/// verbatim, including when a window contains a solid blocker island.
pub(super) fn frame_profile(outer: &[Contour], windows: &[Contour]) -> Vec<Contour> {
    let mut contours = outer.to_vec();
    contours.extend(windows.iter().cloned().map(|mut ring| {
        ring.hole = !ring.hole;
        ring
    }));
    contours
}

/// Check the whole fastener footprint against the profile without building a
/// throwaway 16-gon boolean: the disc lies inside exactly when its center is
/// inside and every ring stays at least a radius away.
fn profile_contains(contours: &[Contour], at: Vec2, radius: f64) -> bool {
    inside_outline(at, contours)
        && contours
            .iter()
            .all(|ring| edge_distance(&ring.points, at) >= radius)
}

fn cut_window(windows: &[Contour], points: Vec<Vec2>) -> Result<Vec<Contour>, String> {
    difference(windows, &[solid_contour(points)])
}

fn blocker_windows(
    ctx: &CompileContext<'_>,
    blocker: &BlockerSpec,
    cavity: &[Contour],
) -> Result<Vec<Contour>, String> {
    // Keycap windows on a standard pitch leave webs far thinner than the
    // top case can print (19 mm windows on a 19.05 mm pitch leave 0.05 mm).
    // Grow each window by half the minimum web, union, then shrink back, so
    // neighbours closer than that web share one opening instead of a sliver.
    let bridge = dfm::process_profile(ctx.config, "top-case").map_or(0.8, |profile| {
        dfm::DfmRuleSet::for_profile(profile).min_web.0
    });
    let mut windows: Vec<Contour> = Vec::new();
    // Running AABB of the accumulated windows. A new keycap rectangle strictly
    // outside it unions by concatenation with no overlay call; overlapping
    // rectangles fall back to the boolean union. Touching rectangles also
    // take the overlay path so shared edges merge exactly as before.
    let mut bounds: Option<(Vec2, Vec2)> = None;
    if let Some(board) = ctx
        .document
        .boards
        .iter()
        .find(|board| board.id == ctx.config.board_id)
    {
        for part in ctx
            .document
            .parts
            .iter()
            .filter(|part| board.part_ids.contains(&part.id))
        {
            let Some(definition) = ctx
                .document
                .definitions
                .iter()
                .find(|definition| definition.id == part.definition_id)
            else {
                continue;
            };
            if !is_switch_position(part, definition) {
                continue;
            }
            let size = part
                .keycap
                .or(definition.keycap)
                .unwrap_or(Vec2 { x: 18.0, y: 18.0 });
            let gap = 2.0 * blocker.gap_mm + bridge;
            let points = centered_rect(Vec2 {
                x: size.x + gap,
                y: size.y + gap,
            })
            .map(|point| part_to_world(point, &part.pose, part.side.clone()))
            .to_vec();
            let (lo, hi) = points_bounds(&points);
            let disjoint = match bounds {
                Some((blo, bhi)) => hi.x < blo.x || lo.x > bhi.x || hi.y < blo.y || lo.y > bhi.y,
                None => true,
            };
            if disjoint {
                windows.push(solid_contour(points));
            } else {
                windows = profile_overlay(
                    &windows,
                    &[solid_contour(points)],
                    BooleanOverlayRule::Union,
                )?;
            }
            bounds = Some(match bounds {
                Some((blo, bhi)) => (
                    Vec2 {
                        x: blo.x.min(lo.x),
                        y: blo.y.min(lo.y),
                    },
                    Vec2 {
                        x: bhi.x.max(hi.x),
                        y: bhi.y.max(hi.y),
                    },
                ),
                None => (lo, hi),
            });
        }
    }
    if windows.is_empty() {
        windows = cavity.to_vec();
    } else {
        windows = intersection(&erode_windows(&windows, bridge / 2.0)?, cavity)?;
    }
    for region in &blocker.blocked_regions {
        windows = cut_window(&windows, region.clone())?;
    }
    Ok(windows)
}

/// Shrink window outlines by `amount` and grow any material island inside them.
fn erode_windows(windows: &[Contour], amount: f64) -> Result<Vec<Contour>, String> {
    let (mut openings, mut islands) = (Vec::new(), Vec::new());
    for ring in windows {
        let mut points = ring.points.clone();
        if polygon_signed_area(&points) < 0.0 {
            points.reverse();
        }
        let delta = if ring.hole { amount } else { -amount };
        let target = if ring.hole {
            &mut islands
        } else {
            &mut openings
        };
        target.extend(
            crate::case::offset_polygon(&points, delta, "top-case-blocker")?
                .into_iter()
                .map(solid_contour),
        );
    }
    if islands.is_empty() {
        Ok(openings)
    } else {
        difference(&openings, &islands)
    }
}

/// Reserve a connected pad wherever a fastener would otherwise land in a window.
/// The pad reaches the nearest edge so a window never leaves a loose island at a
/// bolt. Bridging is only for a pad that is not solidly joined to frame material:
/// a pad overlapping the frame by at least `min_web` needs just its disc cut from
/// the window, otherwise the bridge tab stretches across the opening (further
/// still once bezel overhang moves the window edge inboard), defeating the
/// coverage the overhang asks for.
pub(super) fn reserve_fastener_material(
    windows: &mut Vec<Contour>,
    mount: &Mount,
    min_web: f64,
) -> Result<(), String> {
    let radius = mount.boss_diameter.unwrap_or(mount.hole_diameter + 1.6) / 2.0;
    let circumscribed = radius / (std::f64::consts::PI / 16.0).cos();
    let pad = regular_polygon(mount.at, circumscribed, circumscribed, 16, true);
    // A disc centred `d` inside the window edge joins the frame along a chord of
    // 2·sqrt(r² − d²). Below the minimum web that neck is as loose as an island
    // (which is the d ≥ r case), so it gets the bridge too.
    let solid_join = (radius * radius - (min_web / 2.0).powi(2)).max(0.0).sqrt();
    let needs_bridge = inside_outline(mount.at, windows)
        && windows
            .iter()
            .all(|ring| edge_distance(&ring.points, mount.at) > solid_join);
    let pad = if needs_bridge {
        connected_pad(mount.at, radius, windows)
    } else {
        pad
    };
    *windows = cut_window(windows, pad)?;
    Ok(())
}

fn connected_pad(at: Vec2, radius: f64, bridge_to: &[Contour]) -> Vec<Vec2> {
    let circumscribed = radius / (std::f64::consts::PI / 16.0).cos();
    let pad = regular_polygon(at, circumscribed, circumscribed, 16, true);
    let nearest = bridge_to
        .iter()
        .flat_map(|ring| {
            ring.points
                .iter()
                .zip(ring.points.iter().cycle().skip(1))
                .filter_map(|(&a, &b)| {
                    let delta = sub(b, a);
                    let length_sq = delta.x * delta.x + delta.y * delta.y;
                    let offset = sub(at, a);
                    (length_sq > 0.0).then(|| {
                        add(
                            a,
                            scale(
                                delta,
                                ((offset.x * delta.x + offset.y * delta.y) / length_sq)
                                    .clamp(0.0, 1.0),
                            ),
                        )
                    })
                })
        })
        .min_by(|a, b| distance(*a, at).total_cmp(&distance(*b, at)));
    let Some(edge) = nearest else { return pad };
    convex_hull(
        pad.into_iter()
            .chain(regular_polygon(edge, radius, radius, 16, true))
            .collect(),
    )
}

fn add_blind_closure_seats(
    ctx: &CompileContext<'_>,
    top: &mut CaseIR,
    closures: &[Mount],
    seam: f64,
    seat_depth: f64,
) -> Result<(), (&'static str, String)> {
    require_land(
        closures.is_empty() || mounts::can_receive_blind_screw(ctx.config, "top-case"),
        "blind-receiver",
        || "Select a solid upper-shell process for the blind closure receivers.",
    )?;
    for mount in closures {
        let (semantic, hardware) =
            mounts::receiver_hardware(ctx.config, "top-case", mount.hole_diameter, 0.0, seat_depth);
        if seat_depth < hardware.thread_diameter * 0.75 {
            return Err((
                "blind-receiver",
                "The bezel needs more stock above the seam for blind closure screws.".into(),
            ));
        }
        let id = format!("seat:{}", mount.id);
        top.body.feature_semantics.insert(id.clone(), semantic);
        top.body
            .features
            .get_or_insert_with(Vec::new)
            .push(CaseFeature::RoundSeat {
                id,
                at: mount.at,
                z: seam,
                height: seat_depth,
                diameter: hardware.pilot_diameter,
            });
    }
    Ok(())
}

fn tabbed_plate(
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

fn cutout_windows(plate: &[Contour]) -> Vec<Contour> {
    plate
        .iter()
        .filter(|ring| ring.hole)
        .map(|ring| solid_contour(ring.points.clone()))
        .collect()
}

type RimCavity = (Vec<Contour>, Vec<Contour>, Vec<Contour>, Option<f64>);
type ClosureSet = (Vec<Mount>, Vec<Contour>);

fn solid_contour(points: Vec<Vec2>) -> Contour {
    Contour {
        points,
        hole: false,
    }
}

fn case_ir(
    ctx: &CompileContext<'_>,
    id: &str,
    name: &str,
    z: f64,
    thickness: f64,
    contours: Vec<Contour>,
) -> CaseIR {
    plate_case_ir(
        ctx.document.revision,
        id,
        name,
        &ctx.config.board_id,
        Some(z),
        thickness,
        contours,
    )
}

pub(super) fn build_two_piece(
    ctx: &CompileContext<'_>,
    spec: &TwoPieceSpec,
    mode: PlateMount,
) -> CompiledEnclosure {
    match build_shells(ctx, spec, mode) {
        Ok(out) => out,
        Err((id, message)) => {
            let mut out = CompiledEnclosure::default();
            push_issue(
                &mut out,
                id,
                Severity::Error,
                &message,
                vec!["bottom".into(), "top-case".into()],
            );
            out
        }
    }
}

fn build_shells(
    ctx: &CompileContext<'_>,
    spec: &TwoPieceSpec,
    mode: PlateMount,
) -> Result<CompiledEnclosure, (&'static str, String)> {
    spec.validate()
        .map_err(|message| ("two-piece-spec", message))?;
    let d = ctx.datums;
    let config = ctx.config;
    let integrated = mode == PlateMount::Integrated;
    let tabbed = matches!(mode, PlateMount::Top | PlateMount::Bottom);
    let precise = tabbed || integrated;
    let default_seam = if integrated {
        d.plate_bottom - 0.5
    } else {
        d.parting_seam_z
    };
    let seam = spec.parting_seam_z.unwrap_or(default_seam);
    let requested_top_z = d.plate_top.max(spec.bezel_top_height);
    // A Top Mount blind receiver needs its seat depth plus a solid roof above
    // the plate. When the requested bezel is shorter, the rim itself rises to
    // the receiver height (the body and stack already report that height), so
    // the boss stock stays inside the bezel instead of poking out as posts.
    let receiver_top = if mode == PlateMount::Top {
        requested_top_z.max(d.plate_top + mounts::INSERT_SEAT_DEPTH + joints::MIN_BLIND_ROOF_MM)
    } else {
        requested_top_z
    };
    let top_z = receiver_top;
    let closure_depth = mounts::INSERT_SEAT_DEPTH.min(top_z - seam - joints::MIN_BLIND_ROOF_MM);
    require_land(
        seam > d.floor_z && seam < top_z,
        "parting-seam",
        || "The parting seam must be above the case floor and below the top of the bezel.",
    )?;
    require_land(
        !(integrated && seam > d.plate_bottom),
        "parting-seam",
        || {
            format!(
                "The integrated plate seam (+{seam:.2} mm) must stay at or below the plate underside (+{:.2} mm) so the 1.50 mm switch web is never truncated. Lower parting_seam_z to +{:.2} mm or below.",
                d.plate_bottom, d.plate_bottom
            )
        },
    )?;
    require_land(
        !(mode == PlateMount::Top && requested_top_z <= d.plate_top),
        "plate-mount-receiver",
        || "Top Mount has a zero-depth receiver. Raise bezel_top_height above the plate top.",
    )?;
    require_land(
        !(mode == PlateMount::Top && seam > d.plate_top),
        "parting-seam",
        || "The Top Mount parting seam must stay at or below the upper bearing pads.",
    )?;
    require_land(
        !(mode == PlateMount::Bottom && top_z <= mounts::head_pocket_ceiling(d.plate_top)),
        "plate-mount-head-clearance",
        || "Raise bezel_top_height to enclose the plate screw heads and their 0.40 mm clearance.",
    )?;
    let wall = config.wall_thickness.max(spec.bezel_margin);
    let wall_height = (seam - d.floor_z).max(0.0);
    let mut out = CompiledEnclosure::default();
    if receiver_top > requested_top_z + 1e-6 {
        push_issue(
            &mut out,
            "bezel-top-raised",
            Severity::Warning,
            &format!(
                "Bezel top raised from {requested_top_z:.2} mm to {receiver_top:.2} mm: Top Mount plate-screw receivers need a {:.2} mm seat and a {:.2} mm roof above the plate",
                mounts::INSERT_SEAT_DEPTH,
                joints::MIN_BLIND_ROOF_MM
            ),
            vec!["top-case".into()],
        );
    }
    let (outer, core, mut cavity, radius) = rim_and_cavity(ctx, mode, wall, wall_height, &mut out)?;
    // The bezel window starts from this clean cavity. Closure pads are cut
    // into `cavity` below for the bottom and skirt, but shaping the window
    // (blocker clip, overhang inset) from the padded cavity would inflate
    // those tabs into the opening; fastener lands are instead reserved
    // locally in the finished window further down.
    let window_base = cavity.clone();

    // The resolver may have filled the effective configuration with generic
    // proposals before the precision rim was built. Use only saved anchors.
    let authored = ctx.document.mechanical.as_ref().unwrap_or(config);
    let (closures, protected) = closures_and_joints(
        ctx,
        &mut out,
        mode,
        &core,
        &outer,
        &mut cavity,
        (seam, top_z, closure_depth),
    )?;
    if precise {
        out.suggested_mounts = Some(
            closures
                .iter()
                .map(|mount| ClosureMount::new(ClosureMountKind::Screw, mount.clone()))
                .collect(),
        );
    }
    let mut window = match &spec.blocker {
        Some(blocker) => blocker_windows(ctx, blocker, &window_base).map_err(geometry_error)?,
        None if spec.bezel_overhang > 0.0 => {
            let keycap_clearance = blocker_windows(
                ctx,
                &BlockerSpec {
                    gap_mm: 0.5,
                    blocked_regions: Vec::new(),
                },
                &window_base,
            )
            .map_err(geometry_error)?;
            let resolved = overhang_inset(&window_base, &keycap_clearance, spec.bezel_overhang)
                .map_err(geometry_error)?;
            if resolved.effective < spec.bezel_overhang - 0.05 {
                push_issue(
                    &mut out,
                    "bezel-overhang-reduced",
                    Severity::Warning,
                    &format!(
                        "Bezel overhang reduced from {} mm to {:.2} mm: a larger inset leaves no bezel opening",
                        spec.bezel_overhang, resolved.effective
                    ),
                    vec!["top-case".into()],
                );
            } else if let Some(saturated_at) = resolved.saturated_at
                && spec.bezel_overhang > saturated_at + 0.05
            {
                push_issue(
                    &mut out,
                    "bezel-overhang-saturated",
                    Severity::Warning,
                    &format!(
                        "Bezel overhang beyond {saturated_at:.2} mm has no further effect: keycap clearance already defines the opening"
                    ),
                    vec!["top-case".into()],
                );
            }
            profile_overlay(
                &resolved.inset,
                &keycap_clearance,
                BooleanOverlayRule::Union,
            )
            .map_err(geometry_error)?
        }
        None => window_base.clone(),
    };
    // Reserve each closure land in the finished window. Precise modes used to
    // inherit these pads through the cavity, which the window shaping above
    // would then stretch across the opening.
    for mount in &closures {
        reserve_fastener_material(&mut window, mount, dfm::minimum_web(config))
            .map_err(geometry_error)?;
    }

    apply_opening_allowance(ctx, &mut out);

    let mut bottom = case_ir(
        ctx,
        "bottom",
        "Bottom case",
        d.bottom_z,
        d.bottom_thickness,
        outer.clone(),
    );
    bottom.body.kind = CaseKind::Tray;
    bottom.body.role = Some(BodyRole::BottomCase);
    bottom.body.wall_height = Some(wall_height);
    bottom.body.wall_thickness = Some(wall);
    bottom.body.cavity_corner_radius = radius;

    // The two automatic searches share one fastener band beyond the plate.
    // Keep newly searched plate mounts clear of the closure sites settled
    // above, so the two screw systems alternate along the rim instead of
    // crowding onto the same land a few millimetres apart: each closure pad
    // is excluded with the receiver's minimum web around it, and the search
    // then keeps the plate boss disc clear of that exclusion.
    let plate_exclude = if tabbed && authored.mounts.is_empty() {
        let receiver = if mode == PlateMount::Top {
            "top-case"
        } else {
            "bottom"
        };
        let web = dfm::process_profile(config, receiver).map_or(1.2, |profile| {
            dfm::DfmRuleSet::for_profile(profile).min_web.1
        });
        let mut exclude = protected.clone();
        exclude.extend(closures.iter().map(|mount| {
            let radius = mounts::boss_diameter(config, mount) / 2.0 + web;
            solid_contour(regular_polygon(mount.at, radius, radius, 16, true))
        }));
        exclude
    } else {
        protected.clone()
    };
    let plate_mounts = if tabbed {
        resolve_plate_mounts(ctx, mode, &cavity, &mut window, &plate_exclude, top_z)?
    } else {
        Vec::new()
    };

    let plate_contours = out.plate_contours.as_deref().unwrap_or(ctx.plate_contours);
    let cutouts = cutout_windows(plate_contours);
    // On a raised bezel, the upper rim and fastening pads sit on top of the plate.
    // The lower skirt opens to the full plate cavity.
    let lower_skirt = !integrated && seam < d.plate_top && d.plate_top < top_z;
    if !integrated {
        let plate_window = if seam < d.plate_top && !lower_skirt {
            &window
        } else {
            &cavity
        };
        let plate_profile = if tabbed {
            let stock = intersection(plate_contours, &core).map_err(geometry_error)?;
            let safe_cavity =
                inset_windows(&outer, wall + config.clearance.max(0.4), "plate clearance")
                    .map_err(geometry_error)?;
            tabbed_plate(
                &stock,
                &intersection(&safe_cavity, &cavity).map_err(geometry_error)?,
                &plate_mounts,
                config,
            )
        } else {
            intersection(plate_contours, plate_window)
        }
        .map_err(geometry_error)?;
        for mount in &plate_mounts {
            let radius = mount.hole_diameter / 2.0 + config.clearance;
            let in_plate = profile_contains(&plate_profile, mount.at, radius);
            let hits_cutout = overlaps_pcb(mount.at, 1.8 * mount.hole_diameter, &cutouts);
            require_land(in_plate && !hits_cutout, "plate-mount-land", || {
                let detail = if hits_cutout {
                    "intersects a switch/stabilizer cutout"
                } else {
                    "lies outside solid plate material"
                };
                format!(
                    "Suspension mount '{}' at ({:.1}, {:.1} mm) requires plate material clear of switch and stabilizer openings ({detail}; needs {:.2} mm radius incl. clearance). Move or remove it in Suspension mounts.",
                    mount.id, mount.at.x, mount.at.y, radius
                )
            })?;
        }
        let mut plate = case_ir(
            ctx,
            "plate",
            "Switch plate",
            d.plate_bottom,
            config.plate_thickness,
            plate_profile,
        );
        plate.body.role = Some(BodyRole::Plate);
        out.bodies.push(plate);
    }
    let top_profile = frame_profile(&outer, &window);
    let mut top = case_ir(
        ctx,
        "top-case",
        "Top case",
        seam,
        receiver_top - if lower_skirt { d.plate_top } else { seam },
        top_profile,
    );
    if lower_skirt {
        top.body.kind = CaseKind::Lid;
        let skirt_height = d.plate_top - seam;
        top.body.wall_height = Some(skirt_height);
        top.body.cavity_corner_radius = dfm::cavity_corner_radius(config, "top-case", skirt_height);
    }
    top.body.role = Some(BodyRole::TopCase);
    top.body.wall_thickness = Some(wall);
    if precise {
        add_blind_closure_seats(ctx, &mut top, &closures, seam, closure_depth)?;
    }
    let (manual, _) = enclosure_openings(ctx, false);
    add_openings(
        ctx,
        &mut bottom,
        &mut top,
        seam,
        top_z,
        manual,
        &mut out.diagnostics,
    );

    if mode == PlateMount::Separate {
        out.joints.extend(
            ctx.suspension_bosses
                .iter()
                .map(|mount| suspension_joint(mount, joints::JointKind::RigidSupport, d, config)),
        );
    }

    out.stack = stack::build_stack(
        config,
        d.pcb_bottom,
        d.bottom_foam_z,
        d.battery_z,
        d.battery_height,
        d.bottom_z,
    );
    if integrated {
        out.stack.retain(|layer| layer.id != "plate");
    }
    out.stack.push(MechanicalStackLayer {
        id: "top-case".into(),
        z: seam,
        thickness: receiver_top - seam,
    });
    for (id, z, thickness, contours) in [
        (
            "plate-foam",
            d.plate_foam_z,
            d.plate_foam_thickness,
            ctx.plate_foam_contours,
        ),
        (
            "bottom-foam",
            d.bottom_foam_z,
            d.bottom_foam_thickness,
            ctx.bottom_foam_contours,
        ),
    ] {
        if thickness > 0.0 {
            let mut foam = case_ir(ctx, id, id, z, thickness, contours.to_vec());
            foam.body.role = Some(BodyRole::Foam);
            out.bodies.push(foam);
        }
    }
    let shells = out.bodies.len();
    out.bodies.extend([bottom, top]);
    if precise || spec.lip.is_some() {
        let (mut bottom_ops, mut top_ops, fillet_ops) = shell_ops(
            ctx,
            &out.bodies[shells..],
            &outer,
            &cavity,
            &cutouts,
            spec.lip.as_ref(),
            (mode, top_z),
        )
        .map_err(geometry_error)?;
        out.fillet_ops = fillet_ops;
        for mount in &plate_mounts {
            let relief = mounts::pcb_relief(ctx, mode, mount, !authored.mounts.is_empty());
            mounts::emit_plate_mount(
                ctx,
                mode,
                mount,
                receiver_top,
                relief,
                (&mut top_ops, &mut out),
            );
            let radius = mounts::boss_diameter(config, mount) / 2.0;
            if mode == PlateMount::Bottom && relief.is_none() {
                let land = solid_contour(connected_pad(mount.at, radius, &cavity));
                let land = intersection(&[land], &outer)
                    .and_then(|land| difference(&land, ctx.contours))
                    .map_err(geometry_error)?;
                bottom_ops.extend(
                    profile_extrusions(
                        &land,
                        &format!("perimeter-land:{}", mount.id),
                        d.floor_z,
                        d.plate_bottom,
                    )
                    .map_err(geometry_error)?,
                );
            }
        }
        out.pending_exact_shells
            .extend([("bottom".into(), bottom_ops), ("top-case".into(), top_ops)]);
    }
    if precise {
        // Stage 4 checks authored hardware against the full stock. Stage 5
        // publishes the separate, clipped tabbed plate for fabrication.
        out.plate_contours = Some(frame_profile(&outer, &cutouts));
    }
    Ok(out)
}

fn rim_and_cavity(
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

fn geometry_error(message: String) -> (&'static str, String) {
    ("two-piece-profile", message)
}

fn precise_mode(mode: PlateMount) -> bool {
    matches!(
        mode,
        PlateMount::Top | PlateMount::Bottom | PlateMount::Integrated
    )
}

fn require_land<M: Into<String>>(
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

fn closures_and_joints(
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

fn resolve_plate_mounts(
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

fn add_openings(
    ctx: &CompileContext<'_>,
    bottom: &mut CaseIR,
    top: &mut CaseIR,
    seam: f64,
    top_z: f64,
    manual: Vec<CaseOpening>,
    diagnostics: &mut Vec<Finding>,
) {
    for opening in manual {
        for (body, low, high) in [
            (&mut *bottom, ctx.datums.bottom_z, seam),
            (&mut *top, seam, top_z),
        ] {
            if let Some((z, end)) = clip_z(&opening, low, high) {
                push_opening(&mut *body, opening.points.clone(), z, end);
            }
        }
    }
    for port in ctx.auto_openings {
        let opening = &port.opening;
        let crosses_seam = opening.z < seam && opening.z + opening.height > seam;
        let body = if opening.z < seam {
            &mut *bottom
        } else {
            &mut *top
        };
        let openings = body.body.openings.get_or_insert_with(Vec::new);
        let index = openings.len();
        openings.push(opening.clone());
        body.body
            .feature_semantics
            .insert(format!("opening:{index}"), FeatureSemantic::PortCutout);
        if !crosses_seam {
            // Refit single-body ports to the actual bezel. Stage 3 owns multi-body clipping.
            ports::apply_ports(
                std::slice::from_mut(body),
                std::slice::from_ref(port),
                &[],
                &[],
                true,
                ctx.config,
                diagnostics,
            );
        }
    }
}

fn shell_ops(
    ctx: &CompileContext<'_>,
    shells: &[CaseIR],
    outer: &[Contour],
    cavity: &[Contour],
    cutouts: &[Contour],
    lip: Option<&AlignmentLipSpec>,
    (mode, top_z): (PlateMount, f64),
) -> Result<(Vec<BodyOp>, Vec<BodyOp>, FilletOps), String> {
    let [bottom, top] = shells else {
        return Err("The enclosure requires a bottom and a top shell.".into());
    };
    let d = ctx.datums;
    let seam = top.body.z.unwrap_or(d.parting_seam_z);
    let lip_height = lip.map_or(0.0, |lip| lip.height);
    let mut bottom_ops = profile_extrusions(outer, "bottom-stock", d.bottom_z, seam + lip_height)?;
    let mut fillet_ops = FilletOps::default();
    let mut exact_cuts = Vec::new();
    // The skirt and bottom share a cavity profile across the parting seam.
    let radius = bottom
        .body
        .cavity_corner_radius
        .into_iter()
        .chain(top.body.cavity_corner_radius)
        .max_by(f64::total_cmp);
    let cavity = if let Some(radius) = radius {
        outer
            .iter()
            .flat_map(|ring| {
                let owned: Vec<_> = cavity
                    .iter()
                    .filter(|hole| {
                        boardstudio_contracts::polygon_contains(&ring.points, hole.points[0])
                    })
                    .map(|hole| hole.points.clone())
                    .collect();
                let rounded = crate::case::fillet_profile_with_arcs(
                    &ring.points,
                    &owned,
                    &ring.points,
                    radius,
                    false,
                );
                let points = if let Some(((_, sampled), (_, exact))) = rounded {
                    exact_cuts.extend(exact.into_iter().zip(&sampled).filter_map(
                        |(ring, points)| {
                            has_arcs(&ring).then(|| (solid_contour(points.clone()), ring))
                        },
                    ));
                    sampled
                } else {
                    owned
                };
                points.into_iter().map(solid_contour)
            })
            .collect()
    } else {
        cavity.to_vec()
    };
    for (i, window) in cavity.iter().enumerate() {
        let cavity_op = |ring| BodyOp::SubtractPrism {
            id: format!("cavity:{i}"),
            ring,
            z_min: d.floor_z,
            z_max: seam + lip_height,
            semantic: None,
        };
        bottom_ops.push(cavity_op(ExactRing::from_polygon(&window.points)));
        if let Some((_, ring)) = exact_cuts.iter().find(|(polygon, _)| polygon == window) {
            fillet_ops.push(&bottom.body.id, cavity_op(ring.clone()));
        }
    }

    let mut top_ops = if mode == PlateMount::Integrated {
        let mut ops = profile_extrusions(
            &difference(outer, &cavity)?,
            "lower-bezel",
            seam,
            d.plate_bottom,
        )?;
        ops.extend(profile_extrusions(
            &difference(outer, cutouts)?,
            "integrated-plate",
            d.plate_bottom,
            d.plate_top,
        )?);
        ops.extend(profile_extrusions(
            &top.contours,
            "upper-bezel",
            d.plate_top,
            top_z,
        )?);
        ops
    } else {
        let ledge_z = seam + top.body.wall_height.unwrap_or(0.0);
        let mut ops =
            profile_extrusions(&frame_profile(outer, &cavity), "lower-skirt", seam, ledge_z)?;
        ops.extend(profile_extrusions(
            &top.contours,
            "top-bezel",
            ledge_z,
            top_z,
        )?);
        ops
    };

    if mode == PlateMount::Integrated {
        // The lower bezel's polygon Boolean snaps the cavity to the shared grid.
        // Match complete rings after the same normalization before restoring arcs.
        for (polygon, _) in &mut exact_cuts {
            if let Ok(normalized) = difference(std::slice::from_ref(polygon), &[])
                && let [normalized] = normalized.as_slice()
            {
                *polygon = normalized.clone();
            }
        }
    }
    if !exact_cuts.is_empty() {
        for op in &top_ops {
            let BodyOp::Extrude { id, holes, .. } = op else {
                continue;
            };
            if !(id.starts_with("lower-bezel:") || id.starts_with("lower-skirt:")) {
                continue;
            }
            let mut replacement = op.clone();
            let BodyOp::Extrude {
                holes: exact_holes, ..
            } = &mut replacement
            else {
                continue;
            };
            let mut changed = false;
            for (hole, exact) in holes.iter().zip(exact_holes) {
                let polygon = solid_contour(
                    hole.segments
                        .iter()
                        .filter_map(|segment| match segment {
                            RingSegment::Line { end } => Some(*end),
                            RingSegment::Arc { .. } => None,
                        })
                        .collect(),
                );
                if let Some((_, ring)) = exact_cuts
                    .iter()
                    .find(|(sampled, _)| same_ring(sampled, &polygon))
                {
                    *exact = ring.clone();
                    changed = true;
                }
            }
            if changed {
                fillet_ops.push(&top.body.id, replacement);
            }
        }
    }

    if let Some(lip) = lip {
        let inset = lip.width + lip.radial_clearance;
        let depth = lip.height + lip.vertical_clearance;
        if lip.width >= bottom.body.wall_thickness.unwrap_or(0.0)
            || lip.radial_clearance >= lip.width
            || seam + depth >= top_z
        {
            return Err("The alignment lip and its clearance must fit within the mating wall and bezel height.".into());
        }
        let rabbet_rings = if lip.radial_clearance == 0.0 {
            outer.to_vec()
        } else {
            expanded_outline(outer, 2.0 * lip.radial_clearance, ctx.document.revision)?
        };
        super::shared::emit_alignment_lip_ops(
            Some(&mut bottom_ops),
            Some(&mut top_ops),
            &super::shared::AlignmentLipRequest {
                outer,
                rabbet_rings: &rabbet_rings,
                seam_z: seam,
                tongue_height: lip.height,
                groove_depth: depth,
                tongue_inset: lip.width,
                groove_inset: inset,
            },
        );
    }
    if mode == PlateMount::Integrated && seam < d.plate_bottom {
        for (index, keepout) in ctx.keepouts.entries().iter().enumerate() {
            let z_min = seam.max(keepout.z_range.0);
            let z_max = d.plate_bottom.min(keepout.z_range.1);
            let (rings, z_min, z_max) = match keepout.kind {
                KeepoutKind::SwitchCutout => (
                    crate::case::offset_polygon(
                        &keepout.points,
                        ctx.config.clearance.max(0.4),
                        "switch clip relief",
                    )?,
                    seam,
                    d.plate_bottom,
                ),
                KeepoutKind::Stabilizer | KeepoutKind::ComponentBody | KeepoutKind::SwitchPin
                    if z_max > z_min =>
                {
                    (vec![keepout.points.clone()], z_min, z_max)
                }
                _ => continue,
            };
            for (ring_index, points) in rings.iter().enumerate() {
                top_ops.push(BodyOp::SubtractPrism {
                    id: format!("underside-relief:{index}:{ring_index}"),
                    ring: ExactRing::from_polygon(points),
                    z_min,
                    z_max,
                    semantic: Some(FeatureSemantic::ReliefSlot),
                });
            }
        }
    }
    Ok((bottom_ops, top_ops, fillet_ops))
}

/// Lower deferred exact `BodyOp` shells at the end of Stage 3, after attachments,
/// compiled joints, seam-split ports/inserts, and module openings have all settled
/// against the shells' real footprint contours. Preserves `shell.contours` so kernel
/// preparation still populates `PreparedCaseIR.regions` for DFM and module occupancy.
///
/// Returns one error [`Finding`] per shell whose legacy features cannot lower.
/// Callers must merge these into the assembly diagnostics and block generation.
pub fn lower_pending_exact_shells(
    bodies: &mut [CaseIR],
    mut pending: Vec<(String, Vec<BodyOp>)>,
) -> Vec<Finding> {
    if pending.is_empty() {
        return Vec::new();
    }
    // If bottom carries an upward alignment lip, relieve it wherever top-case openings
    // dip below `lip_top` (including seam-split ports and daughterboard corridors).
    let lip_top = pending
        .iter()
        .find(|(id, _)| id == "bottom")
        .and_then(|(_, ops)| {
            ops.iter().find_map(|op| match op {
                BodyOp::StepRabbet { z_max, .. } => Some(*z_max),
                _ => None,
            })
        });
    if let Some(lip_top) = lip_top
        && let Some(top_openings) = bodies
            .iter()
            .find(|b| b.body.id == "top-case")
            .and_then(|b| b.body.openings.as_ref())
            .cloned()
        && let Some((_, bottom_ops)) = pending.iter_mut().find(|(id, _)| id == "bottom")
    {
        for (index, opening) in top_openings.iter().enumerate() {
            let z_max = (opening.z + opening.height).min(lip_top);
            if z_max > opening.z {
                bottom_ops.push(BodyOp::SubtractPrism {
                    id: format!("lip-clearance:{index}"),
                    ring: ExactRing::from_polygon(&opening.points),
                    z_min: opening.z,
                    z_max,
                    semantic: None,
                });
            }
        }
    }
    let mut diagnostics = Vec::new();
    for (body_id, mut ops) in pending {
        let Some(shell) = bodies.iter_mut().find(|b| b.body.id == body_id) else {
            continue;
        };
        let body = &mut shell.body;
        let span = MountShellSpan::from_body(body);
        let mounts = body.mounts.take().unwrap_or_default();
        lower_mounts_to_ops(
            span,
            &mounts,
            body.features.as_deref().unwrap_or(&[]),
            &body.feature_semantics,
            &mut ops,
        );
        let features = body.features.take().unwrap_or_default();
        if let Err(message) =
            lower_legacy_features_to_ops(&features, &mut body.feature_semantics, &mut ops)
        {
            diagnostics.push(Finding {
                id: "mechanical:exact-shell-lowering".into(),
                severity: Severity::Error,
                scope: Scope::Case,
                message,
                target_ids: vec![body_id.clone()],
            });
        }
        for (index, opening) in body.openings.take().into_iter().flatten().enumerate() {
            let key = format!("opening:{index}");
            ops.push(BodyOp::SubtractPrism {
                semantic: body.feature_semantics.remove(&key),
                id: format!("{key}:{}", ops.len()),
                ring: ExactRing::from_polygon(&opening.points),
                z_min: opening.z,
                z_max: opening.z + opening.height,
            });
        }
        body.allow_multi_shell = shell
            .contours
            .iter()
            .filter(|ring| !ring.hole)
            .nth(1)
            .is_some();
        // DFM reads the tool radius while the ops still carry sampled contours.
        body.ops = ops;
    }
    diagnostics
}

#[cfg(test)]
pub(super) mod tests;
