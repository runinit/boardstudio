use super::super::shared::*;
use super::constants::*;
use super::tabs::{PcbTab, keycap_envelopes, required_offset};
use crate::geometry2d::polygon_within_contours as contained;
use crate::mechanical::dfm;
use crate::mechanical::types::expanded_outline;
use crate::model::*;

pub(super) struct HorizontalEnvelope {
    pub(super) compressed: f64,
    pub(super) travel: f64,
    pub(super) front: f64,
    pub(super) o_ring_channel_offset: f64,
    pub(super) rail_inner: f64,
    pub(super) groove_inner_offset: f64,
    pub(super) seam: f64,
    pub(super) pad_inner: f64,
    pub(super) pocket_outer: f64,
    pub(super) outer_offset: f64,
    pub(super) cavity_offset: f64,
    pub(super) clearance: f64,
    pub(super) carrier_bottom: f64,
    pub(super) carrier_top: f64,
    pub(super) wall: f64,
    pub(super) contact: f64,
}

pub(super) struct InternalEnvelope {
    pub(super) compressed: f64,
    pub(super) front: f64,
    pub(super) o_ring_channel_offset: f64,
    pub(super) rail_inner: f64,
    pub(super) groove_inner_offset: f64,
    pub(super) seam: f64,
    pub(super) pad_inner: f64,
    pub(super) contact: f64,
    pub(super) floor_z: f64,
    pub(super) bottom_z: f64,
    pub(super) length: f64,
    pub(super) boss_depth: f64,
    pub(super) top_height: f64,
    pub(super) boss_radius: f64,
    pub(super) closure_radius: f64,
    pub(super) cavity_offset: f64,
    pub(super) outer_offset: f64,
    pub(super) clearance: f64,
    pub(super) carrier_bottom: f64,
    pub(super) carrier_top: f64,
    pub(super) parting: f64,
    pub(super) wall: f64,
    pub(super) travel_down: f64,
}

/// Expand a 4-vertex rectangle outward by `amount` along its edge normals,
/// returning `None` for non-rectangular quads so callers fall back to the
/// boolean offset. Right angles are verified so trapezoids or rotated
/// non-rectangular clearance volumes never take the analytic path.
pub(super) fn expand_rectangle(points: &[Vec2], amount: f64) -> Option<Vec<Vec2>> {
    // Shared kernel expansion (identical per-vertex arithmetic); the kernel
    // normalizes winding to CCW, so restore the input winding and start
    // vertex this module's callers expect.
    let mut expanded = crate::geometry2d::offset_convex_rectangle(points, amount)?;
    if crate::geometry2d::cross(points[0], points[1], points[2]) < 0.0 {
        expanded.reverse();
    }
    Some(expanded)
}

pub(super) fn closure_land(
    c: &Candidate,
    env: &InternalEnvelope,
    extra_width: f64,
    outer_inset: f64,
) -> Vec<Vec2> {
    rectangle(
        c,
        2. * env.closure_radius + extra_width,
        -env.front,
        env.outer_offset - outer_inset,
    )
}

fn select_closure_screw(
    settings: &InternalGasketConfiguration,
    seam: f64,
    bottom_z: f64,
    floor_z: f64,
    clearance: f64,
) -> Result<(f64, f64), String> {
    let hardware = &settings.hardware;
    let grip = seam - (bottom_z + hardware.head_height);
    let length_correction = match hardware.length_datum {
        ScrewLengthDatum::UnderHead => 0.,
        ScrewLengthDatum::Overall => hardware.head_height,
        ScrewLengthDatum::Unresolved => {
            return Err(
                "Selected screw length datum is unresolved; supply a product drawing or explicit Custom datum.".into(),
            );
        }
    };
    if hardware.head_profile == ScrewHeadProfile::Countersunk
        && hardware.length_datum != ScrewLengthDatum::Overall
    {
        return Err("Countersunk screw length must use the overall-length datum.".into());
    }
    let available: Vec<_> = hardware
        .screw_lengths
        .iter()
        .copied()
        .filter(|l| hardware.fixed_length.is_none_or(|fixed| fixed == *l))
        .collect();
    let fits = |length: f64| {
        let reach = length - length_correction;
        reach - hardware.tip_allowance >= grip + hardware.thread_start + hardware.engagement
            && reach <= grip + hardware.seat_depth - hardware.bottoming_clearance
    };
    if let Some(length) = available
        .iter()
        .copied()
        .filter(|l| fits(*l))
        .min_by(f64::total_cmp)
    {
        return Ok((length, 0.));
    }
    available
        .iter()
        .copied()
        .filter_map(|length| {
            let depth = grip
                + hardware.thread_start
                + hardware.engagement
                + hardware.tip_allowance
                - (length - length_correction);
            (depth > 0. && depth < seam - floor_z - clearance && length > length_correction)
                .then_some((length, depth))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .ok_or_else(|| {
            "No listed screw reaches the insert with a supported boss and receiving clearance; choose a compatible length or insert.".into()
        })
}

pub(super) struct EnvelopeContext<'a> {
    pub(super) document: &'a ProjectDoc,
    pub(super) config: &'a MechanicalConfiguration,
    pub(super) settings: &'a InternalGasketConfiguration,
    pub(super) spec: GasketSpec<'a>,
    pub(super) foam: &'a MechanicalGasketLayout,
}

pub(super) fn resolve_horizontal_envelope(
    ctx: &EnvelopeContext<'_>,
    component_volumes: &[(String, CaseOpening)],
    rings: &[Contour],
    tabs: &[PcbTab],
) -> Result<(HorizontalEnvelope, Vec<Vec<Vec2>>), String> {
    let &EnvelopeContext {
        document,
        config,
        settings,
        spec,
        foam,
    } = ctx;
    let style = spec.style;
    let carrier = effective_carrier(spec);
    let two_piece = spec.two_piece;
    let clearance = config.clearance.max(settings.tolerance);
    let compressed = spec
        .compression
        .map(|compression| compression.free_thickness_mm * (1. - compression.preload_ratio))
        .unwrap_or_else(|| crate::mechanical::datums::gasket_compressed_thickness(foam));
    let travel = spec
        .compression
        .map(|compression| compression.downward_travel_mm)
        .unwrap_or(config.gasket_travel.unwrap_or(INTERNAL_GASKET_TRAVEL));
    let lateral = spec
        .compression
        .map(|compression| compression.lateral_clearance_mm)
        .unwrap_or(0.);
    let front =
        (settings.support_clearance.unwrap_or(config.clearance) + settings.tolerance).max(lateral);
    // Suspension datum branches on the carrier: plate tabs (Blossom) seat at
    // +1.80/+6.70 around the switch plate, PCB tabs (Cherish-75) at -3.30/+1.70
    // around the PCB (2.0 mm Poron at 15% preload = 1.70 mm assembled).
    let (carrier_bottom, carrier_top) = match carrier {
        GasketCarrier::Plate => (
            config.plate_to_pcb,
            config.plate_to_pcb + config.plate_thickness,
        ),
        GasketCarrier::Pcb => (-config.pcb_thickness, 0.),
    };
    let seam = carrier_top + compressed;
    let contact = carrier_bottom - compressed;
    let mut caps = keycap_envelopes(document, config)?;
    let mut component_envelopes = vec![];
    for (_, volume) in component_volumes {
        // Rectangular component volumes expand analytically; only genuinely
        // polygonal volumes pay for a boolean offset.
        let expanded = match expand_rectangle(&volume.points, clearance) {
            Some(points) => vec![Contour {
                points,
                hole: false,
            }],
            None => expanded_outline(
                &[Contour {
                    points: volume.points.clone(),
                    hole: false,
                }],
                clearance,
                document.revision,
            )?,
        };
        if volume.z + volume.height + travel + settings.tolerance > seam {
            caps.extend(expanded.iter().map(|c| c.points.clone()));
        }
        component_envelopes.extend(expanded.into_iter().map(|c| c.points));
    }
    let component_offset = required_offset(rings, &component_envelopes, document.revision)?;
    let cap_offset = required_offset(rings, &caps, document.revision)?;
    let pad_inner = front.max(cap_offset) + TAB_MARGIN;
    let maximum_width = foam
        .supports
        .iter()
        .filter_map(|s| s.width)
        .fold(foam.width, f64::max)
        .max(tabs.iter().map(|tab| tab.width).fold(0., f64::max));
    let pocket_outer = match style {
        GasketStyle::GasketSock => pad_inner + maximum_width + TAB_MARGIN + SOCK_WALL + clearance,
        GasketStyle::ORing => (pad_inner + maximum_width + TAB_MARGIN + clearance)
            .max(front + foam.width.clamp(1.5, 4.0) + clearance + 1.0),
        _ => pad_inner + maximum_width + TAB_MARGIN + clearance,
    };
    let wall = two_piece
        .map(|spec| config.wall_thickness.max(spec.bezel_margin))
        .unwrap_or(config.wall_thickness);
    let o_ring_cs = if style == GasketStyle::ORing {
        match spec.compression {
            Some(compression) => compression.free_thickness_mm.clamp(1.5, 4.0),
            None if config.gasket_layout.is_some() => foam.width.clamp(1.5, 4.0),
            None => 2.0,
        }
    } else {
        0.0
    };
    let o_ring_channel_offset = if style == GasketStyle::ORing {
        front + o_ring_cs + clearance
    } else {
        0.0
    };
    let rail_inner = o_ring_channel_offset.max(front).max(cap_offset);
    let step_dims = two_piece
        .and_then(|spec| spec.lip.as_ref())
        .map(|lip| (lip.width, lip.radial_clearance))
        .or(match spec.closure {
            Some(CaseClosureSpec::Magnets {
                radial_clearance_mm,
                ..
            }) => Some((1.0, *radial_clearance_mm)),
            Some(CaseClosureSpec::MagneticRails {
                radial_clearance_mm,
                ..
            }) => Some((1.0, *radial_clearance_mm)),
            _ => None,
        });
    let groove_inner_offset = step_dims
        .map(|(step_width, step_rc)| (wall + step_rc).max(step_width + step_rc + 0.4))
        .unwrap_or(0.0);
    let closure_cavity_floor = match spec.closure {
        Some(CaseClosureSpec::Magnets { diameter_mm, .. }) => {
            let pocket_diameter = diameter_mm + MAGNET_POCKET_ALLOWANCE_MM;
            let required_outer = rail_inner
                + MAGNET_MIN_WALL_MM
                + clearance
                + pocket_diameter
                + MAGNET_MIN_WALL_MM
                + groove_inner_offset
                + OFFSET_GRID_ALLOWANCE;
            required_outer - wall
        }
        Some(CaseClosureSpec::MagneticRails {
            strip_width_mm,
            recess_clearance_mm,
            min_wall_mm,
            ..
        }) => {
            let channel_width = strip_width_mm + 2.0 * recess_clearance_mm;
            let required_outer = rail_inner
                + min_wall_mm
                + channel_width
                + min_wall_mm
                + groove_inner_offset
                + OFFSET_GRID_ALLOWANCE;
            required_outer - wall
        }
        _ => 0.0,
    };
    let cavity_radius = dfm::cavity_corner_radius(config, "bottom", travel + compressed);
    let cavity_offset = dfm::cavity_clearance(config.clearance, cavity_radius)
        .max(component_offset)
        .max(
            pocket_outer + settings.tolerance + OFFSET_GRID_ALLOWANCE
                - (wall - settings.minimum_wall),
        )
        .max(closure_cavity_floor);
    let outer_offset = cavity_offset + wall;
    Ok((
        HorizontalEnvelope {
            compressed,
            travel,
            front,
            o_ring_channel_offset,
            rail_inner,
            groove_inner_offset,
            seam,
            pad_inner,
            pocket_outer,
            outer_offset,
            cavity_offset,
            clearance,
            carrier_bottom,
            carrier_top,
            wall,
            contact,
        },
        caps,
    ))
}

pub(super) fn resolve_internal_envelope(
    ctx: &EnvelopeContext<'_>,
    result: &MechanicalAssembly,
    component_volumes: &[(String, CaseOpening)],
    rings: &[Contour],
    tabs: &[PcbTab],
) -> Result<(InternalEnvelope, Vec<Vec<Vec2>>), String> {
    let &EnvelopeContext {
        config,
        settings,
        spec,
        ..
    } = ctx;
    let hardware = &settings.hardware;
    let carrier = effective_carrier(spec);
    let two_piece = spec.two_piece;
    let (h, caps) = resolve_horizontal_envelope(ctx, component_volumes, rings, tabs)?;
    let (
        compressed,
        travel,
        front,
        o_ring_channel_offset,
        rail_inner,
        groove_inner_offset,
        seam,
        pad_inner,
        pocket_outer,
        clearance,
        carrier_bottom,
        carrier_top,
        wall,
        contact,
    ) = (
        h.compressed,
        h.travel,
        h.front,
        h.o_ring_channel_offset,
        h.rail_inner,
        h.groove_inner_offset,
        h.seam,
        h.pad_inner,
        h.pocket_outer,
        h.clearance,
        h.carrier_bottom,
        h.carrier_top,
        h.wall,
        h.contact,
    );
    let old_bottom = result
        .case
        .bodies
        .iter()
        .find(|b| b.body.id == "bottom")
        .ok_or("Bottom case is missing")?;
    // Apply the motion reserve to occupied layers. A fixed module support
    // can extend below that envelope and already sets the nominal floor.
    let nominal_floor = old_bottom.body.z.unwrap_or(0.) + old_bottom.body.thickness;
    // A battery recessed below the nominal floor already carries its gasket
    // travel reserve in `battery_z`; counting it again here would subtract
    // `travel + tolerance` twice and collapse the wedge recess.
    let battery_recessed = result
        .stack
        .iter()
        .any(|layer| layer.id == "battery" && layer.z < nominal_floor - 1e-6);
    let occupied_bottom = result
        .stack
        .iter()
        .filter(|layer| {
            matches!(layer.id.as_str(), "pcb" | "bottom-foam")
                || (!battery_recessed && layer.id == "battery")
        })
        .map(|layer| layer.z)
        .chain(component_volumes.iter().map(|(_, volume)| volume.z))
        .fold(-config.pcb_thickness, f64::min);
    let (mut floor_z, mut bottom_z) = crate::mechanical::datums::gasket_floor_and_bottom(
        config,
        settings,
        nominal_floor,
        occupied_bottom,
        travel,
    );
    if carrier == GasketCarrier::Pcb {
        // The lower pad seat hangs below the PCB: drop the floor so support
        // towers keep at least 1 mm of height even on component-free boards
        // (whose occupied floor would otherwise sit above the seat).
        let tower_floor = contact - 1.;
        if floor_z > tower_floor {
            bottom_z -= floor_z - tower_floor;
            floor_z = tower_floor;
        }
    }
    if contact <= floor_z {
        return Err("Lower pad leaves no positive support tower above the floor.".into());
    }
    // The shell parting defaults to the upper gasket seat; an authored seam
    // may split the sandwich anywhere between the seats, but never outside
    // them: the seats stay on opposing shells so closure torque compresses the
    // shell seam without changing pad preload.
    let parting = two_piece
        .and_then(|spec| spec.parting_seam_z)
        .unwrap_or(seam);
    if !(contact <= parting && parting <= seam) {
        return Err(format!(
            "The gasket parting seam ({parting:.2} mm) must lie within the pad sandwich ({contact:.2}..{seam:.2} mm) so shell closure cannot change pad preload."
        ));
    }
    let (length, boss_depth) =
        select_closure_screw(settings, parting, bottom_z, floor_z, clearance)?;
    let mut top_height = (hardware.seat_depth - boss_depth + hardware.roof).max(hardware.roof);
    // `bezel_top_height` is measured from `pcb_top = 0.0` (matching `EnclosureDatums`).
    let bezel_top = two_piece.map(|spec| spec.bezel_top_height).unwrap_or(
        if spec.plate_mode == PlateMode::Plateless {
            PLATELESS_BEZEL_TOP_MM
        } else {
            PLATED_BEZEL_TOP_MM
        },
    );
    if bezel_top.is_finite() && bezel_top > parting {
        top_height = top_height.max(bezel_top - parting);
    }
    let boss_radius = hardware.insert_diameter / 2. + hardware.surround;
    let closure_radius = (hardware.head_diameter.max(hardware.insert_diameter) / 2.
        + hardware.surround)
        .max(if boss_depth > 0. {
            boss_radius + clearance + hardware.surround
        } else {
            0.
        });
    let closure_cavity_floor = if matches!(
        spec.closure,
        Some(CaseClosureSpec::Magnets { .. } | CaseClosureSpec::MagneticRails { .. })
    ) {
        h.cavity_offset
    } else {
        front + 2. * closure_radius + settings.tolerance - wall
    };
    let cavity_radius = dfm::cavity_corner_radius(config, "bottom", parting - floor_z);
    let cavity_offset = dfm::cavity_clearance(config.clearance, cavity_radius)
        .max(h.cavity_offset)
        .max(
            pocket_outer + settings.tolerance + OFFSET_GRID_ALLOWANCE
                - (wall - settings.minimum_wall),
        )
        .max(closure_cavity_floor);
    let outer_offset = cavity_offset + wall;
    Ok((
        InternalEnvelope {
            compressed,
            front,
            o_ring_channel_offset,
            rail_inner,
            groove_inner_offset,
            seam,
            pad_inner,
            contact,
            floor_z,
            bottom_z,
            length,
            boss_depth,
            top_height,
            boss_radius,
            closure_radius,
            cavity_offset,
            outer_offset,
            clearance,
            carrier_bottom,
            carrier_top,
            parting,
            wall,
            travel_down: travel,
        },
        caps,
    ))
}

pub(super) fn tag_last_gasket_body(result: &mut MechanicalAssembly, group: ExplosionGroup) {
    if let Some(body) = result.case.bodies.last_mut() {
        body.body.explosion_group = Some(group);
    }
}

/// Inset a plate's outer rings, keeping cutouts that stay strictly inside.
/// Returns `None` when any outer vanishes or any cutout breaks out.
///
/// Results are memoized in a 16-entry thread-local cache keyed by the exact
/// input bytes (FNV-1a fingerprint plus full-key equality), so repeated
/// `wall_thickness` sweeps over an unchanged plate pay no `i_overlay` cost.
type InsetPlateCacheValue = Option<Vec<Contour>>;
type InsetPlateCacheEntries = std::collections::VecDeque<(u64, Vec<u8>, InsetPlateCacheValue)>;
pub(super) fn inset_plate_contours(plate: &[Contour], inset: f64) -> Option<Vec<Contour>> {
    fn fingerprint(plate: &[Contour], inset: f64) -> (u64, Vec<u8>) {
        let mut hash = 0xcbf29ce484222325u64;
        let mut key = Vec::new();
        let mut mix = |bytes: &[u8]| {
            key.extend_from_slice(bytes);
            for byte in bytes {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x100000001b3);
            }
        };
        mix(&inset.to_bits().to_le_bytes());
        mix(&(plate.len() as u64).to_le_bytes());
        for ring in plate {
            mix(&[u8::from(ring.hole)]);
            mix(&(ring.points.len() as u64).to_le_bytes());
            for point in &ring.points {
                mix(&point.x.to_bits().to_le_bytes());
                mix(&point.y.to_bits().to_le_bytes());
            }
        }
        (hash, key)
    }
    thread_local! {
        static ENTRIES: std::cell::RefCell<InsetPlateCacheEntries> =
            const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
    }
    let (hash, key) = fingerprint(plate, inset);
    if let Some(hit) = ENTRIES.with(|entries| {
        let mut entries = entries.borrow_mut();
        let position = entries
            .iter()
            .position(|(cached_hash, cached_key, _)| *cached_hash == hash && cached_key == &key)?;
        let entry = entries.remove(position)?;
        let value = entry.2.clone();
        entries.push_back(entry);
        Some(value)
    }) {
        return hit;
    }
    let computed = compute_inset_plate_contours(plate, inset);
    ENTRIES.with(|entries| {
        let mut entries = entries.borrow_mut();
        if entries.len() >= 16 {
            entries.pop_front();
        }
        entries.push_back((hash, key, computed.clone()));
    });
    computed
}

fn compute_inset_plate_contours(plate: &[Contour], inset: f64) -> InsetPlateCacheValue {
    let mut inset_outer = Vec::new();
    for ring in plate.iter().filter(|ring| !ring.hole) {
        let shrunk = crate::case::offset_polygon(&ring.points, -inset, "plate-bezel-clearance")
            .ok()?
            .into_iter()
            .filter(|points| points.len() >= 3)
            .map(|points| Contour {
                hole: false,
                points,
            })
            .collect::<Vec<_>>();
        if shrunk.is_empty() {
            return None;
        }
        inset_outer.extend(shrunk);
    }
    if inset_outer.is_empty() {
        return None;
    }
    let mut inset_plate = inset_outer.clone();
    for hole in plate.iter().filter(|ring| ring.hole) {
        if !contained(&hole.points, &inset_outer) {
            return None;
        }
        inset_plate.push(hole.clone());
    }
    Some(inset_plate)
}

/// Outboard closure-rail block around one magnet site: spans the full rail
/// like a screw land so the pocket walls stay connected to the shell.
pub(super) fn magnet_land_dims(
    c: &Candidate,
    rail_inner: f64,
    outer_offset: f64,
    half: f64,
    extra_width: f64,
    outer_inset: f64,
) -> Vec<Vec2> {
    rectangle(
        c,
        2. * half + extra_width,
        -rail_inner,
        outer_offset - outer_inset,
    )
}

pub(super) fn magnet_land(
    c: &Candidate,
    env: &InternalEnvelope,
    half: f64,
    extra_width: f64,
    outer_inset: f64,
) -> Vec<Vec2> {
    magnet_land_dims(
        c,
        env.rail_inner,
        env.outer_offset,
        half,
        extra_width,
        outer_inset,
    )
}
