//! Two-piece enclosure geometry shared by the plate mounting architectures.

mod profile;
mod shells;

use super::mounts;
use super::overlap;
use super::shared::*;
use super::shared::{
    ArchitectureCompiler, CompileContext, CompiledEnclosure, PlateMount, apply_opening_allowance,
    bottom_underside, difference, enclosure_openings, flat_body, has_arcs, intersection,
    profile_overlay, push_issue, push_opening_ops, suspension_joint,
};
use crate::geometry::BooleanOverlayRule;
use crate::geometry2d::{regular_polygon, same_ring};
use crate::mechanical::{
    clearance::overlaps_pcb, dfm, joints, keepouts::KeepoutKind, stack, tilt,
    types::expanded_outline,
};
use crate::model::*;
use profile::{
    blocker_windows, closures_and_joints, cutout_windows, geometry_error, overhang_inset,
    profile_contains, require_land, resolve_plate_mounts, rim_and_cavity, tabbed_plate,
};
use shells::{ShellParams, add_blind_closure_seats, band_extrusions, shell_body, simple_shells};

fn check_driver_access(
    section: &overlap::ShellSection,
    mount: &Mount,
    bottom_z: f64,
    hardware: &joints::JointHardwareSpec,
    clearance: f64,
) -> Result<(), String> {
    if section.skirt_lower_z >= bottom_z + hardware.head_height {
        return Ok(());
    }
    let ring = section
        .skirt_inner
        .iter()
        .find(|ring| {
            !ring.hole && crate::geometry2d::inside_outline(mount.at, std::slice::from_ref(ring))
        })
        .ok_or_else(|| format!("Closure {} lies outside the inner skirt wall.", mount.id))?;
    joints::check_bottom_driver_clearance(
        &mount.id,
        mount.at,
        &ring.points,
        hardware.thread_diameter,
        clearance,
    )?;
    Ok(())
}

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
    let receiver_top = d
        .resolved_two_piece_top_z(&config.architecture)
        .unwrap_or(requested_top_z);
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
    // Wave 2 overlap: the structural perimeter above never shrinks; the shroud
    // expands outward from it. Drops driving the skirt below the exterior
    // bottom (the deepest wedge corner under tilt) plus the authored edge
    // clearance block here; sculpting trims the actual skirt stock XY-varying
    // to that offset plane after all 2.5D cuts.
    let overlap_section = spec
        .overlap
        .as_ref()
        .map(|overlap_spec| {
            // Common shell underside shared with the gasket path (silent by
            // construction: the builders below resolve the same plane into the
            // real diagnostics, so reporting here would duplicate warnings).
            let floor = d.bottom_z + d.bottom_thickness;
            let deepest = tilt::resolve_shell_underside(
                &config.exterior_profile,
                &outer,
                d.bottom_z,
                floor,
                d.enclosure_top_for_config(config),
            )
            .map_or(d.bottom_z, |underside| underside.z_deepest);
            overlap::ShellSection::resolve(
                &outer,
                seam,
                overlap_spec,
                ctx.document.revision,
                overlap::skirt_lower_limit_z(deepest, overlap_spec.edge_clearance_mm),
            )
        })
        .transpose()
        .map_err(|message| ("shell-overlap", message))?;
    // Authored tongues register on the structural wall, inside the shroud.
    let lip = spec.lip.as_ref();
    // Top-side bands build on the expanded shroud; every bottom-side profile
    // (tub, cavity, closures, plate) stays on the structural perimeter.
    let top_outer: &[Contour] = overlap_section
        .as_ref()
        .map_or(&outer, |section| section.skirt_outer.as_slice());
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
    if let Some(section) = &overlap_section {
        // All shell closures enter through the bottom, including TopMount.
        // Plate attachment screws are resolved separately below.
        for mount in &closures {
            let (_, hardware) = joints::receiver_hardware(
                config,
                "top-case",
                mount.hole_diameter,
                seam - d.bottom_z,
                closure_depth,
            );
            check_driver_access(section, mount, d.bottom_z, &hardware, config.clearance)
                .map_err(|message| ("overlap-driver-clearance", message))?;
        }
    }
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
        let plate = flat_body(
            ctx,
            "plate",
            "Switch plate",
            BodyRole::Plate,
            d.plate_bottom,
            config.plate_thickness,
            plate_profile,
        )
        .map_err(geometry_error)?;
        out.bodies.push(plate);
    }
    let top_profile = frame_profile(top_outer, &window);
    let top_thickness = receiver_top - if lower_skirt { d.plate_top } else { seam };
    let skirt_height = lower_skirt.then_some(d.plate_top - seam);
    let top_radius =
        skirt_height.and_then(|height| dfm::cavity_corner_radius(config, "top-case", height));
    let shells = ShellParams {
        mode,
        seam,
        top_z,
        wall,
        wall_height,
        radius,
        top_thickness,
        skirt_height,
        top_radius,
    };
    // Overlapping shells always stage: the explicit bands keep the interior
    // cavity on the structural grid while the bezel widens onto the shroud
    // (the plain lid path would inset its cavity from the expanded exterior).
    let (mut bottom, mut top) = if precise || lip.is_some() || overlap_section.is_some() {
        let (mut bottom, mut top) = staged_shells(
            ctx,
            &shells,
            &outer,
            top_outer,
            &cavity,
            &cutouts,
            &top_profile,
            lip,
            &mut out.diagnostics,
        )
        .map_err(geometry_error)?;
        for mount in &plate_mounts {
            let relief = mounts::pcb_relief(ctx, mode, mount, !authored.mounts.is_empty());
            mounts::emit_plate_mount(
                ctx,
                mode,
                mount,
                receiver_top,
                relief,
                (&mut top.body.ops, &mut out),
            );
            let radius = mounts::boss_diameter(config, mount) / 2.0;
            if mode == PlateMount::Bottom && relief.is_none() {
                let land = solid_contour(connected_pad(mount.at, radius, &cavity));
                let land = intersection(&[land], &outer)
                    .and_then(|land| difference(&land, ctx.contours))
                    .map_err(geometry_error)?;
                bottom.body.ops.extend(
                    band_extrusions(
                        &land,
                        &format!("perimeter-land:{}", mount.id),
                        d.floor_z,
                        d.plate_bottom,
                    )
                    .map_err(geometry_error)?,
                );
            }
        }
        (bottom, top)
    } else {
        simple_shells(ctx, &shells, &outer, top_profile, &mut out.diagnostics)
            .map_err(geometry_error)?
    };
    // Common overlapping finish (shared with the gasket compiler via
    // `overlap::apply_overlap_to_top` / `overlap::apply_seam_seat`): real top
    // stock below the seam, the exterior shroud as the
    // live-placement/USB-reach perimeter, full-depth manual cuts through the
    // skirt, and the optional seam-gasket groove in the bottom structural
    // wall. Bottom-up closures are untouched. Wave 3G preserves both the
    // structural skeleton and the exterior shroud directly (no lossy inset).
    out.structural_shell_contours = outer.clone();
    if let Some(section) = &overlap_section {
        overlap::apply_overlap_to_top(&mut top, section, top_z)
            .map_err(|message| ("shell-overlap", message))?;
        overlap::apply_seam_seat(&mut bottom, section, wall, ctx.document.revision)
            .map_err(|message| ("shell-overlap", message))?;
        out.outer_shell_contours = section.skirt_outer.clone();
    } else {
        out.outer_shell_contours = outer.clone();
    }
    if precise {
        add_blind_closure_seats(ctx, &mut top, &closures, seam, closure_depth)?;
    }
    let (manual, _) = enclosure_openings(ctx, false);
    push_opening_ops(&mut bottom, &manual, Some((d.bottom_z, seam)));
    let top_band_lo = overlap_section
        .as_ref()
        .map_or(seam, |section| section.skirt_lower_z);
    push_opening_ops(&mut top, &manual, Some((top_band_lo, top_z)));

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
    let (top_stack_z, top_stack_thickness) = overlap_section
        .as_ref()
        .map_or((seam, receiver_top - seam), |section| {
            (section.skirt_lower_z, receiver_top - section.skirt_lower_z)
        });
    out.stack.push(MechanicalStackLayer {
        id: "top-case".into(),
        z: top_stack_z,
        thickness: top_stack_thickness,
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
            let foam = flat_body(ctx, id, id, BodyRole::Foam, z, thickness, contours.to_vec())
                .map_err(geometry_error)?;
            out.bodies.push(foam);
        }
    }
    out.bodies.extend([bottom, top]);
    if let Some(section) = &overlap_section {
        build_seam_seal(ctx, &mut out, section).map_err(|message| ("shell-overlap", message))?;
    }
    if precise {
        // Stage 4 checks authored hardware against the full stock. Stage 5
        // publishes the separate, clipped tabbed plate for fabrication.
        out.plate_contours = Some(frame_profile(&outer, &cutouts));
    }
    Ok(out)
}

/// Emits the optional silicone seam seal as separate soft bodies plus BOM
/// materials on the rigid overlap path, mirroring the gasket path's
/// `build_seam_gasket_elements`: one annular [`BodyRole::GasketElement`] band
/// per structural outer region (no suspension explosion group, no support
/// record, never affecting travel or preload) with matching `seam-gasket:*`
/// material entries. The groove void is cut by
/// [`overlap::apply_seam_seat`]; this builds the seal that fills it.
fn build_seam_seal(
    ctx: &CompileContext<'_>,
    out: &mut CompiledEnclosure,
    section: &overlap::ShellSection,
) -> Result<(), String> {
    let Some(gasket) = section.seam_gasket else {
        return Ok(());
    };
    let depth = gasket.width_mm - section.radial_clearance_mm;
    if depth <= 0.0 {
        return Err(format!(
            "Seam gasket width ({:.2} mm) must exceed the overlap radial clearance ({:.2} mm) so the seal spans the sliding gap and meets the skirt.",
            gasket.width_mm, section.radial_clearance_mm
        ));
    }
    let (inner_offset, outer_offset) = (-depth, section.radial_clearance_mm);
    let (z, thickness) = (
        section.structural_parting_z - gasket.thickness_mm,
        gasket.thickness_mm,
    );
    let multi = section.bottom_outer.len() > 1;
    let region_ids = crate::gasket::shared::region_ids_for_rings(
        ctx.document,
        &ctx.config.board_id,
        &section.bottom_outer,
    );
    for (outer, region) in section.bottom_outer.iter().zip(region_ids.iter()) {
        let bands = crate::case::offset_polygon(&outer.points, outer_offset, "seam-gasket")?;
        if bands.is_empty() {
            return Err(
                "The seam gasket offset vanished; narrow the gasket or check the case outline."
                    .into(),
            );
        }
        let mut contours: Vec<Contour> = bands
            .into_iter()
            .map(|points| Contour {
                hole: false,
                points,
            })
            .collect();
        let inners = crate::case::offset_polygon(&outer.points, inner_offset, "seam-gasket")?;
        if inners.is_empty() {
            return Err(format!(
                "Case region {region} is too small for the {depth:.2} mm seam gasket groove; narrow the gasket or add radial clearance."
            ));
        }
        for mut inner in inners {
            inner.reverse();
            contours.push(Contour {
                hole: true,
                points: inner,
            });
        }
        let center = (outer_offset + inner_offset) / 2.0;
        let centerline = crate::case::offset_polygon(&outer.points, center, "seam-gasket")?;
        let measured = if centerline.is_empty() {
            crate::case::offset_polygon(&outer.points, outer_offset, "seam-gasket")?
        } else {
            centerline
        };
        let perimeter: f64 = measured
            .iter()
            .filter(|points| points.len() >= 2)
            .map(|points| {
                points
                    .iter()
                    .enumerate()
                    .map(|(index, point)| {
                        crate::geometry2d::distance(*point, points[(index + 1) % points.len()])
                    })
                    .sum::<f64>()
            })
            .sum();
        let body_id = if multi {
            format!("gasket:seam:{region}")
        } else {
            "gasket:seam".into()
        };
        crate::gasket::shared::push_gasket_element_body(
            ctx.config,
            ctx.document.revision,
            out,
            body_id.clone(),
            z,
            thickness,
            contours,
        );
        // Deliberately no explosion-group tag: the step seal carries no
        // suspension load and must never read as an upper/lower gasket.
        out.generated_materials
            .push(MechanicalMaterialSpecification {
                adhesive_thickness: 0.0,
                id: if multi {
                    format!("seam-gasket:{region}")
                } else {
                    "seam-gasket:perimeter".into()
                },
                feature_id: body_id,
                quantity: 1,
                size: Vec3 {
                    x: perimeter,
                    y: gasket.width_mm,
                    z: gasket.thickness_mm,
                },
                preset_id: None,
                material: Some("Silicone seam gasket".into()),
                notes: "Step-seam dust seal; carries no suspension load.".into(),
            });
    }
    Ok(())
}
/// Precision/lip two-piece shells: a bottom tub whose cavity carries the
/// closure lands, and a top bezel built from skirt/bezel (or integrated
/// plate) bands. Cavity fillets are emitted as exact arcs on both halves.
/// `outer` is the structural perimeter (bottom tub, cavity grouping); every
/// top-side band builds on `top_outer` (the expanded shroud under overlap,
/// otherwise the same perimeter).
#[allow(clippy::too_many_arguments)]
fn staged_shells(
    ctx: &CompileContext<'_>,
    p: &ShellParams,
    outer: &[Contour],
    top_outer: &[Contour],
    cavity: &[Contour],
    cutouts: &[Contour],
    top_profile: &[Contour],
    lip: Option<&AlignmentLipSpec>,
    diagnostics: &mut Vec<Finding>,
) -> Result<(CaseIR, CaseIR), String> {
    let d = ctx.datums;
    let (mode, seam, top_z) = (p.mode, p.seam, p.top_z);
    let lip_height = lip.map_or(0.0, |lip| lip.height);
    let floor = d.bottom_z + d.bottom_thickness;
    let underside = bottom_underside(ctx, outer, d.bottom_z, floor, "bottom", diagnostics);
    let stock_z_min = underside.map_or(d.bottom_z, |u| u.stock_z_min);
    let mut bottom_ops = band_extrusions(outer, "bottom-stock", stock_z_min, seam + lip_height)?;
    let mut exact_cuts = Vec::new();
    // The skirt and bottom share a cavity profile across the parting seam.
    let radius = p
        .radius
        .into_iter()
        .chain(p.top_radius)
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
                let rounded = crate::case::fillet_profile_with_arcs(&ring.points, &owned, radius);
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
        let ring = exact_cuts
            .iter()
            .find(|(polygon, _)| polygon == window)
            .map_or_else(
                || ExactRing::from_polygon(&window.points),
                |(_, ring)| ring.clone(),
            );
        bottom_ops.push(BodyOp::SubtractPrism {
            id: format!("cavity:{i}"),
            ring,
            z_min: d.floor_z,
            z_max: seam + lip_height,
            semantic: None,
        });
    }

    let mut top_ops = if mode == PlateMount::Integrated {
        let mut ops = band_extrusions(
            &difference(top_outer, &cavity)?,
            "lower-bezel",
            seam,
            d.plate_bottom,
        )?;
        ops.extend(band_extrusions(
            &difference(top_outer, cutouts)?,
            "integrated-plate",
            d.plate_bottom,
            d.plate_top,
        )?);
        ops.extend(band_extrusions(
            top_profile,
            "upper-bezel",
            d.plate_top,
            top_z,
        )?);
        ops
    } else {
        let ledge_z = seam + p.skirt_height.unwrap_or(0.0);
        let mut ops = band_extrusions(
            &frame_profile(top_outer, &cavity),
            "lower-skirt",
            seam,
            ledge_z,
        )?;
        ops.extend(band_extrusions(top_profile, "top-bezel", ledge_z, top_z)?);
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
    // Restore the exact cavity arcs on the skirt/bezel holes that share the
    // bottom's cavity profile.
    for op in &mut top_ops {
        let BodyOp::Extrude { id, holes, .. } = op else {
            continue;
        };
        if !(id.starts_with("lower-bezel:") || id.starts_with("lower-skirt:")) {
            continue;
        }
        for hole in holes.iter_mut() {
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
                *hole = ring.clone();
            }
        }
    }

    if let Some(lip) = lip {
        let inset = lip.width + lip.radial_clearance;
        let depth = lip.height + lip.vertical_clearance;
        if lip.width >= p.wall || lip.radial_clearance >= lip.width || seam + depth >= top_z {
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
    // Exact arcs carry the cavity tool radius, so these shells publish
    // without the sampled-profile `cavity_corner_radius`.
    let (bottom_z, bottom_thickness) = underside.map_or((d.bottom_z, d.bottom_thickness), |u| {
        (u.z_deepest, floor - u.z_deepest)
    });
    let bottom = shell_body(
        ctx,
        ("bottom", "Bottom case", BodyRole::BottomCase),
        bottom_z,
        bottom_thickness,
        outer.to_vec(),
        bottom_ops,
    );
    let top = shell_body(
        ctx,
        ("top-case", "Top case", BodyRole::TopCase),
        seam,
        p.top_thickness,
        top_profile.to_vec(),
        top_ops,
    );
    Ok((bottom, top))
}

/// Seat semantics whose bores terminate blind inside the receiver stock.
fn is_blind_receiver(semantic: Option<FeatureSemantic>) -> bool {
    matches!(
        semantic,
        Some(
            FeatureSemantic::HeatSetInsert
                | FeatureSemantic::HeatSetInsertLead
                | FeatureSemantic::TappedHole
        )
    )
}

/// Stage-3 finishing pass over the settled `BodyOp`s of the two-piece (and
/// gasket) shells, run after joints, ports, top windows, and module openings.
///
/// - Blind receiver seats terminate in bounded bores: drop any full-height
///   `hole:*` mount drill at the same XY so it never punches through the far
///   exterior face (the seats are emitted in Stage 2, before joint drills).
/// - When the bottom carries an upward alignment lip, relieve it wherever a
///   top-case opening (manual openings, ports, windows) dips below the lip top.
pub fn relieve_alignment_lips(bodies: &mut [CaseIR]) {
    for body in bodies.iter_mut() {
        let seats: Vec<Vec2> = body
            .body
            .ops
            .iter()
            .filter_map(|op| match op {
                BodyOp::SubtractCylinder { at, semantic, .. }
                | BodyOp::SubtractCone { at, semantic, .. }
                    if is_blind_receiver(*semantic) =>
                {
                    Some(*at)
                }
                _ => None,
            })
            .collect();
        if seats.is_empty() {
            continue;
        }
        body.body.ops.retain(|op| {
            !matches!(op, BodyOp::SubtractCylinder { id, at, .. }
            if id.starts_with("hole:")
                && seats.iter().any(|seat| {
                    (seat.x - at.x).abs() < 1e-9 && (seat.y - at.y).abs() < 1e-9
                }))
        });
    }
    let Some(lip_top) = bodies
        .iter()
        .find(|body| body.body.role == BodyRole::BottomCase)
        .and_then(|body| {
            body.body.ops.iter().find_map(|op| match op {
                BodyOp::StepRabbet { z_max, .. } => Some(*z_max),
                _ => None,
            })
        })
    else {
        return;
    };
    let relief: Vec<(ExactRing, f64, f64)> = bodies
        .iter()
        .filter(|body| body.body.role == BodyRole::TopCase)
        .flat_map(|body| &body.body.ops)
        .filter_map(|op| match op {
            BodyOp::SubtractPrism {
                ring,
                z_min,
                z_max,
                semantic:
                    None
                    | Some(
                        FeatureSemantic::PortCutout
                        | FeatureSemantic::AccessHole
                        | FeatureSemantic::DisplayWindow,
                    ),
                ..
            } if z_max.min(lip_top) > *z_min => Some((ring.clone(), *z_min, z_max.min(lip_top))),
            _ => None,
        })
        .collect();
    let Some(bottom) = bottom_case_mut(bodies) else {
        return;
    };
    for (index, (ring, z_min, z_max)) in relief.into_iter().enumerate() {
        let id = crate::mechanical::shell_builder::unique_op_id_in_ops(
            &bottom.body.ops,
            &format!("lip-clearance:{index}"),
        );
        bottom.body.ops.push(BodyOp::SubtractPrism {
            id,
            ring,
            z_min,
            z_max,
            semantic: None,
        });
    }
}

fn bottom_case_mut(bodies: &mut [CaseIR]) -> Option<&mut CaseIR> {
    bodies
        .iter_mut()
        .find(|body| body.body.role == BodyRole::BottomCase)
}

#[cfg(test)]
pub(super) mod tests;
