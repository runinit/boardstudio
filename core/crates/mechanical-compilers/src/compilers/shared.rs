//! Shared enclosure compiler types and stage helpers.

use crate::mechanical::datums::EnclosureDatums;
use crate::mechanical::dfm;
use crate::mechanical::joints::{JointKind, JointSpec};
use crate::mechanical::keepouts::KeepoutMap;
use crate::mechanical::ports::AutoPort;
use crate::mechanical::stack::build_stack;
use crate::mechanical::tilt::ResolvedUnderside;
pub use crate::mechanical::types::{
    TRAY_PLATE_DRIVER_HOLE_MM, TRAY_RECESSED_RIM_TOP_MM, is_monolithic_tray, push_subtract_prism,
};
use crate::model::*;
use boardstudio_core_mechanical_base::mechanical::shell_builder::ShellBuilder;
use std::collections::BTreeMap;

use crate::geometry2d::{add, convex_hull, distance, inside_outline, regular_polygon, scale, sub};
use crate::mechanical::keepouts::edge_distance;

pub struct CompileContext<'a> {
    pub document: &'a ProjectDoc,
    pub config: &'a MechanicalConfiguration,
    pub contours: &'a [Contour],
    pub plate_contours: &'a [Contour],
    pub frame_contours: &'a [Contour],
    pub plate_foam_contours: &'a [Contour],
    pub bottom_foam_contours: &'a [Contour],
    pub profile_openings: &'a [CaseOpening],
    pub auto_openings: &'a [AutoPort],
    pub component_volumes: &'a [(String, CaseOpening)],
    pub keepouts: &'a KeepoutMap,
    pub datums: &'a EnclosureDatums,
    pub suspension_bosses: &'a [Mount],
    pub prior_blocked: bool,
    /// Non-`None` when the exterior profile has a positive typing angle or a
    /// non-zero tenting angle, anchored at `z_origin = 0.0` over Stage-1 bounds.
    pub underside_tilt: Option<crate::mechanical::tilt::SlopedUnderside>,
}

impl CompileContext<'_> {
    pub fn has_underside_tilt(&self) -> bool {
        self.underside_tilt.is_some()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GasketCompiledOutputs {
    pub supports: Vec<MechanicalGasketSupport>,
    pub tracks: Vec<MechanicalGasketTrack>,
    pub closure_sites: Vec<MechanicalClosureSite>,
    pub magnetic_rails: Vec<ResolvedMagneticRail>,
}

#[derive(Default)]
pub struct CompiledEnclosure {
    pub bodies: Vec<CaseIR>,
    pub stack: Vec<MechanicalStackLayer>,
    pub joints: Vec<JointSpec>,
    pub diagnostics: Vec<Finding>,
    pub generated_hardware: Vec<MechanicalHardwareSpecification>,
    pub generated_materials: Vec<MechanicalMaterialSpecification>,
    pub gasket_outputs: Option<GasketCompiledOutputs>,
    pub suggested_mounts: Option<Vec<ClosureMount>>,
    pub plate_contours: Option<Vec<Contour>>,
    pub nominal_plate_contours: Option<Vec<Contour>>,
    pub extra_ports: Vec<AutoPort>,
    pub live_gasket: Option<LiveGasketContext>,
    pub live_magnetic_shell: Option<LiveMagneticShell>,
    pub outer_shell_contours: Vec<Contour>,
    pub generation_blocked: bool,
}

pub(crate) trait ArchitectureCompiler {
    /// Compiler-selection test seam (the only consumer is the
    /// `select_compiler` test); not part of the production surface.
    #[cfg(test)]
    fn name(&self) -> &'static str;
    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure;
    fn post_prepare_validate(
        &self,
        _resolver: &mut crate::mechanical::types::MechanicalResolver<'_>,
        _component_volumes: &[(String, CaseOpening)],
        _prepared: &PreparedCaseAssemblyIR,
    ) {
    }
}

pub(super) fn push_issue(
    out: &mut CompiledEnclosure,
    id: &str,
    severity: Severity,
    message: &str,
    targets: Vec<String>,
) {
    if severity == Severity::Error {
        out.generation_blocked = true;
    }
    out.diagnostics.push(Finding {
        id: format!("mechanical:{id}"),
        severity,
        scope: Scope::Case,
        message: message.into(),
        target_ids: targets,
    });
}

/// Single alignment-tongue [`BodyOp::StepRabbet`] for ring `index`.
/// Shared by [`emit_alignment_lip_ops`] and bespoke staging loops.
pub(super) fn alignment_lip_op(
    index: usize,
    ring: &Contour,
    seam_z: f64,
    tongue_height: f64,
    tongue_inset: f64,
) -> BodyOp {
    BodyOp::StepRabbet {
        id: format!("alignment-lip:{index}"),
        ring: ExactRing::from_polygon(&ring.points),
        z_min: seam_z,
        z_max: seam_z + tongue_height,
        inset: tongue_inset,
        semantic: Some(FeatureSemantic::AlignmentLip),
    }
}

/// Single alignment-groove [`BodyOp::StepRabbet`] for ring `index`.
/// Shared by [`emit_alignment_lip_ops`] and the gasket groove loop, which
/// interleaves interior restoration per ring (order-sensitive) and cannot
/// take the batched half.
pub(super) fn alignment_rabbet_op(
    index: usize,
    ring: &Contour,
    seam_z: f64,
    groove_depth: f64,
    groove_inset: f64,
) -> BodyOp {
    BodyOp::StepRabbet {
        id: format!("alignment-rabbet:{index}"),
        ring: ExactRing::from_polygon(&ring.points),
        z_min: seam_z,
        z_max: seam_z + groove_depth,
        inset: -groove_inset,
        semantic: Some(FeatureSemantic::AlignmentLip),
    }
}

/// Geometry for one alignment tongue-and-groove pair: the bottom tongue
/// stands proud of the parting seam by `tongue_height` with a positive
/// `tongue_inset`, and the top groove mirrors it with `groove_depth` and a
/// negative `groove_inset`.
pub(super) struct AlignmentLipRequest<'a> {
    pub outer: &'a [Contour],
    pub rabbet_rings: &'a [Contour],
    pub seam_z: f64,
    pub tongue_height: f64,
    pub groove_depth: f64,
    pub tongue_inset: f64,
    pub groove_inset: f64,
}

/// Shared alignment tongue-and-groove [`BodyOp::StepRabbet`] emission for
/// two-piece skirts and gasket stepped shells. Either sink may be `None` when
/// the caller stages the two halves at different points (gasket stock vs.
/// groove interior). Op ids (`alignment-lip:{i}` / `alignment-rabbet:{i}`)
/// match the historical per-compiler output exactly.
pub(super) fn emit_alignment_lip_ops(
    bottom_ops: Option<&mut Vec<BodyOp>>,
    top_ops: Option<&mut Vec<BodyOp>>,
    request: &AlignmentLipRequest<'_>,
) {
    if let Some(bottom_ops) = bottom_ops {
        bottom_ops.extend(request.outer.iter().enumerate().map(|(index, ring)| {
            alignment_lip_op(
                index,
                ring,
                request.seam_z,
                request.tongue_height,
                request.tongue_inset,
            )
        }));
    }
    if let Some(top_ops) = top_ops {
        top_ops.extend(
            request
                .rabbet_rings
                .iter()
                .enumerate()
                .map(|(index, ring)| {
                    alignment_rabbet_op(
                        index,
                        ring,
                        request.seam_z,
                        request.groove_depth,
                        request.groove_inset,
                    )
                }),
        );
    }
}

pub(super) fn cnc_body_contours(
    config: &MechanicalConfiguration,
    revision: u64,
    contours: Vec<Contour>,
    radius: Option<f64>,
    out: &mut CompiledEnclosure,
) -> Vec<Contour> {
    let clearance = config.clearance;
    let relief = dfm::cavity_clearance(clearance, radius) - clearance;
    if relief <= 0.0 {
        return contours;
    }
    match crate::mechanical::types::expanded_outline(&contours, relief, revision) {
        Ok(expanded) if expanded.len() == contours.len() => expanded,
        Ok(_) => {
            push_issue(
                out,
                "cnc-cavity-clearance",
                Severity::Error,
                "CNC corner clearance merges disconnected case regions.",
                vec![],
            );
            contours
        }
        Err(message) => {
            push_issue(
                out,
                "cnc-cavity-clearance",
                Severity::Error,
                &message,
                vec![],
            );
            contours
        }
    }
}

pub(super) fn enclosure_openings(
    ctx: &CompileContext<'_>,
    include_auto_openings: bool,
) -> (Vec<CaseOpening>, BTreeMap<String, FeatureSemantic>) {
    let mut feature_semantics = BTreeMap::new();
    let mut openings: Vec<CaseOpening> = ctx
        .config
        .openings
        .iter()
        .flatten()
        .map(MechanicalOpening::as_case_opening)
        .collect();
    openings.extend(ctx.profile_openings.iter().cloned());
    if include_auto_openings {
        for port in ctx.auto_openings {
            let idx = openings.len();
            openings.push(port.opening.clone());
            feature_semantics.insert(format!("opening:{idx}"), FeatureSemantic::PortCutout);
        }
    }
    (openings, feature_semantics)
}

fn validate_sheet_and_middle_frame(
    integrated: bool,
    sheet_bottom: bool,
    middle_frame: bool,
    out: &mut CompiledEnclosure,
) {
    if sheet_bottom && !middle_frame && !integrated {
        push_issue(
            out,
            "sheet-enclosure",
            Severity::Warning,
            "A sheet bottom without a middle frame leaves the assembly sides open.",
            vec!["bottom".into()],
        );
    }
    if middle_frame && (!sheet_bottom || integrated) {
        push_issue(
            out,
            "middle-frame-configuration",
            Severity::Error,
            "A separate middle frame requires a sheet bottom and a separate plate.",
            vec!["middle-frame".into()],
        );
    }
}

pub(super) fn build_base_enclosure(
    ctx: &CompileContext<'_>,
    is_gasket: bool,
    integrated: bool,
    sheet_bottom: bool,
    middle_frame: bool,
    out: &mut CompiledEnclosure,
) {
    build_base_bodies(
        ctx,
        BaseFlags {
            is_gasket,
            integrated,
            sheet_bottom,
            middle_frame,
            raise_tray_rim: false,
        },
        out,
    );
}

/// Tray base enclosure. A monolithic tub (neither integrated nor sheet
/// bottom) raises its perimeter wall from the plate underside to the
/// configured rim top instead of stopping flush at the plate.
pub(super) fn build_tray_enclosure(
    ctx: &CompileContext<'_>,
    integrated: bool,
    sheet_bottom: bool,
    middle_frame: bool,
    out: &mut CompiledEnclosure,
) {
    build_base_bodies(
        ctx,
        BaseFlags {
            is_gasket: false,
            integrated,
            sheet_bottom,
            middle_frame,
            raise_tray_rim: !integrated && !sheet_bottom,
        },
        out,
    );
}

#[derive(Clone, Copy)]
struct BaseFlags {
    is_gasket: bool,
    integrated: bool,
    sheet_bottom: bool,
    middle_frame: bool,
    raise_tray_rim: bool,
}

fn build_base_bodies(ctx: &CompileContext<'_>, flags: BaseFlags, out: &mut CompiledEnclosure) {
    let BaseFlags {
        is_gasket,
        integrated,
        sheet_bottom,
        middle_frame,
        raise_tray_rim,
    } = flags;
    let config = ctx.config;
    let datums = ctx.datums;
    let revision = ctx.document.revision;

    out.stack.extend(build_stack(
        config,
        datums.pcb_bottom,
        datums.bottom_foam_z,
        datums.battery_z,
        datums.battery_height,
        datums.bottom_z,
    ));

    validate_sheet_and_middle_frame(integrated, sheet_bottom, middle_frame, out);

    // Walled bodies rise from the floor to the plate underside, less the
    // gasket's downward travel.
    let nominal_wall = config.plate_to_pcb
        - datums.floor_z
        - if is_gasket {
            config
                .architecture
                .gasket_compression()
                .map_or(0.0, |compression| compression.downward_travel_mm)
        } else {
            0.0
        };
    // Raw auto-ports are left to Stage 3 port fitting; only manual and
    // profile openings are cut here.
    let (manual, _) = enclosure_openings(ctx, false);

    if config.plate_thickness > 0.0 {
        let plate = if integrated {
            let radius = dfm::cavity_corner_radius(config, "plate", nominal_wall);
            let contours =
                cnc_body_contours(config, revision, ctx.plate_contours.to_vec(), radius, out);
            lid_shell(
                ctx,
                ShellSpec {
                    id: "plate",
                    name: "plate",
                    role: BodyRole::Plate,
                    z: datums.bottom_z + datums.bottom_thickness,
                    thickness: config.plate_thickness,
                    wall_height: nominal_wall,
                    wall_thickness: config.wall_thickness,
                    radius,
                    contours,
                },
            )
            .map(|mut plate| {
                push_opening_ops(&mut plate, &manual, None);
                // The integrated frame cavity can leave the switch plate as
                // a separate island from its surrounding frame band.
                plate.body.allow_multi_shell = true;
                plate
            })
        } else {
            let contours =
                cnc_body_contours(config, revision, ctx.plate_contours.to_vec(), None, out);
            flat_body(
                ctx,
                "plate",
                "plate",
                BodyRole::Plate,
                config.plate_to_pcb,
                config.plate_thickness,
                contours,
            )
        };
        push_built(
            out,
            "plate",
            plate.map(|mut plate| {
                plate.body.wall_thickness = Some(config.wall_thickness);
                plate
            }),
        );
    }

    if datums.bottom_thickness > 0.0 {
        let tray = !integrated && !sheet_bottom;
        let mut wall_height = (!integrated).then_some(nominal_wall);
        let mut radius = if tray {
            dfm::cavity_corner_radius(config, "bottom", nominal_wall)
        } else {
            None
        };
        let mut contours =
            cnc_body_contours(config, revision, ctx.frame_contours.to_vec(), radius, out);
        if raise_tray_rim {
            let rim_wall = tray_rim_wall_height(ctx, out);
            // The deeper recessed pocket needs a corner radius solved for its
            // true depth (the CNC depth-to-radius rule), not the nominal
            // shallow-wall radius, plus the matching outer CNC relief so the
            // rounded cavity stays clear of sharp PCB corners.
            let new_radius = dfm::cavity_corner_radius(config, "bottom", rim_wall);
            let old_relief = dfm::cavity_clearance(config.clearance, radius) - config.clearance;
            let new_relief = dfm::cavity_clearance(config.clearance, new_radius) - config.clearance;
            if new_relief > old_relief + 1e-9 {
                match crate::mechanical::types::expanded_outline(
                    &contours,
                    new_relief - old_relief,
                    revision,
                ) {
                    Ok(expanded) if expanded.len() == contours.len() => contours = expanded,
                    Ok(_) => push_issue(
                        out,
                        "cnc-cavity-clearance",
                        Severity::Error,
                        "CNC corner clearance merges disconnected case regions.",
                        vec![],
                    ),
                    Err(message) => push_issue(
                        out,
                        "cnc-cavity-clearance",
                        Severity::Error,
                        &message,
                        vec![],
                    ),
                }
            }
            wall_height = Some(rim_wall);
            radius = new_radius;
        }
        let bottom = bottom_shell(
            ctx,
            ShellSpec {
                id: "bottom",
                name: "bottom",
                role: BodyRole::BottomCase,
                z: datums.bottom_z,
                thickness: datums.bottom_thickness,
                wall_height: if tray {
                    wall_height.unwrap_or(0.0)
                } else {
                    0.0
                },
                wall_thickness: config.wall_thickness,
                radius,
                contours,
            },
            &mut out.diagnostics,
        )
        .map(|mut bottom| {
            bottom.body.wall_height = wall_height;
            if !integrated {
                push_opening_ops(&mut bottom, &manual, None);
            }
            bottom
        });
        push_built(out, "bottom", bottom);
    }

    for (id, z, thickness, contours) in [
        (
            "plate-foam",
            datums.plate_foam_z,
            config.plate_foam_thickness,
            ctx.plate_foam_contours,
        ),
        (
            "bottom-foam",
            datums.bottom_foam_z,
            config.bottom_foam_thickness,
            ctx.bottom_foam_contours,
        ),
    ] {
        if thickness <= 0.0 {
            continue;
        }
        let contours = cnc_body_contours(config, revision, contours.to_vec(), None, out);
        let foam =
            flat_body(ctx, id, id, BodyRole::Foam, z, thickness, contours).map(|mut foam| {
                foam.body.wall_thickness = Some(config.wall_thickness);
                foam.body.explosion_group = Some(match id {
                    "plate-foam" => crate::model::ExplosionGroup::Plate,
                    _ => crate::model::ExplosionGroup::BottomShell,
                });
                foam
            });
        push_built(out, id, foam);
    }

    if sheet_bottom && middle_frame && !integrated {
        build_middle_frame(ctx, out);
    }
}

/// Inputs for one housing body built through [`ShellBuilder`].
pub(super) struct ShellSpec<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub role: BodyRole,
    /// Nominal base: the bottom of a floor slab or of a lid's wall band.
    pub z: f64,
    /// Floor (tray) or roof (lid) slab thickness.
    pub thickness: f64,
    /// Wall band above the floor (tray) or below the roof (lid); `0.0` for a
    /// flat slab.
    pub wall_height: f64,
    pub wall_thickness: f64,
    pub radius: Option<f64>,
    pub contours: Vec<Contour>,
}

/// Push a built body, or block generation with a
/// `mechanical:shell-lowering:{id}` error when its ops could not be built.
pub(super) fn push_built(out: &mut CompiledEnclosure, id: &str, body: Result<CaseIR, String>) {
    match body {
        Ok(body) => out.bodies.push(body),
        Err(message) => push_issue(
            out,
            &format!("shell-lowering:{id}"),
            Severity::Error,
            &message,
            vec![id.into()],
        ),
    }
}

/// Flat sheet body (`plate:{i}` extrusions): plates, foams, spacers, and
/// sandwich switch-plate layers.
pub(super) fn flat_body(
    ctx: &CompileContext<'_>,
    id: &str,
    name: &str,
    role: BodyRole,
    z: f64,
    thickness: f64,
    contours: Vec<Contour>,
) -> Result<CaseIR, String> {
    Ok(ShellBuilder::flat_plate(
        ctx.document.revision,
        id,
        name,
        ctx.config.board_id.clone(),
        role,
        z,
        thickness,
        contours,
    )?
    .build())
}

/// Flat housing layer (`shell-stock:{i}` extrusions, flat roles such as `BodyRole::Plate`/`MidLayer`):
/// bezels without a skirt, the middle frame, and sandwich layers.
pub(super) fn flat_shell(
    ctx: &CompileContext<'_>,
    id: &str,
    name: &str,
    role: BodyRole,
    z: f64,
    thickness: f64,
    contours: Vec<Contour>,
) -> Result<CaseIR, String> {
    let mut builder = ShellBuilder::multi_band_shell(
        ctx.document.revision,
        id,
        name,
        ctx.config.board_id.clone(),
        role,
        z,
        thickness,
        None,
        None,
        contours.clone(),
    );
    builder.extrude_band("shell-stock", &contours, z, z + thickness)?;
    let body = builder.build();
    Ok(body)
}

/// Lid with its walls below the roof slab: `shell-stock:{i}` over
/// `[z, z + wall_height + thickness]`, then arc-filleted `cavity:{i}:{j}`
/// windows offset `wall_thickness` inside each exterior over the wall band.
pub(super) fn lid_shell(ctx: &CompileContext<'_>, spec: ShellSpec<'_>) -> Result<CaseIR, String> {
    let ShellSpec {
        id,
        name,
        role,
        z,
        thickness,
        wall_height,
        wall_thickness,
        radius,
        contours,
    } = spec;
    let wall_top = z + wall_height.max(0.0);
    let mut builder = ShellBuilder::multi_band_shell(
        ctx.document.revision,
        id,
        name,
        ctx.config.board_id.clone(),
        role,
        z,
        thickness,
        Some(wall_height),
        Some(wall_thickness),
        contours.clone(),
    );
    builder.extrude_band("shell-stock", &contours, z, wall_top + thickness)?;
    if wall_top > z {
        for (i, (outer, _)) in crate::case::group_outer_and_holes(&contours, id)?
            .into_iter()
            .enumerate()
        {
            for (j, ring) in filleted_cavity_rings(&outer, wall_thickness, radius, id)?
                .into_iter()
                .enumerate()
            {
                builder.subtract_prism(&format!("cavity:{i}:{j}"), ring, z, wall_top, None);
            }
        }
    }
    let body = builder.build();
    Ok(body)
}

/// Bottom housing through [`ShellBuilder::walled_tub`]: floor slab plus an
/// optional arc-filleted wall band (`wall_height == 0.0` leaves a flat floor
/// slab). With an underside tilt the stock extrudes from below the deepest
/// wedge corner of the final `contours`.
pub(super) fn bottom_shell(
    ctx: &CompileContext<'_>,
    spec: ShellSpec<'_>,
    diagnostics: &mut Vec<Finding>,
) -> Result<CaseIR, String> {
    let floor = spec.z + spec.thickness;
    let underside = bottom_underside(ctx, &spec.contours, spec.z, floor, spec.id, diagnostics);
    let mut body = ShellBuilder::walled_tub(
        ctx.document.revision,
        spec.id,
        spec.name,
        ctx.config.board_id.clone(),
        spec.z,
        floor,
        floor + spec.wall_height.max(0.0),
        spec.wall_thickness,
        spec.radius,
        underside,
        spec.contours,
    )?
    .build();
    body.body.role = spec.role;
    Ok(body)
}

/// Underside tilt resolved on a bottom shell's final exterior, or `None` when
/// the exterior profile carries no typing/tenting angle.
pub(super) fn bottom_underside(
    ctx: &CompileContext<'_>,
    contours: &[Contour],
    base: f64,
    floor: f64,
    id: &str,
    diagnostics: &mut Vec<Finding>,
) -> Option<ResolvedUnderside> {
    if !ctx.has_underside_tilt() {
        return None;
    }
    ResolvedUnderside::resolve(
        ctx.config,
        ctx.datums,
        contours,
        base,
        floor,
        None,
        id,
        diagnostics,
    )
}

/// Inner cavity windows `wall_thickness` inside `outer`, as exact rings with
/// arc fillets of `radius` when the profile accepts them.
pub(super) fn filleted_cavity_rings(
    outer: &[Vec2],
    wall_thickness: f64,
    radius: Option<f64>,
    id: &str,
) -> Result<Vec<ExactRing>, String> {
    let raw = crate::case::offset_polygon(outer, -wall_thickness, id)?;
    let filleted =
        radius.and_then(|radius| crate::case::fillet_profile_with_arcs(outer, &raw, radius));
    Ok(match filleted {
        Some(((_, sampled), (_, exact))) => sampled
            .iter()
            .enumerate()
            .map(|(j, points)| {
                exact
                    .get(j)
                    .filter(|ring| has_arcs(ring))
                    .cloned()
                    .unwrap_or_else(|| ExactRing::from_polygon(points))
            })
            .collect(),
        None => raw
            .iter()
            .map(|points| ExactRing::from_polygon(points))
            .collect(),
    })
}

pub(super) fn has_arcs(ring: &ExactRing) -> bool {
    ring.segments
        .iter()
        .any(|segment| matches!(segment, RingSegment::Arc { .. }))
}

/// Cut manual/profile openings into `body` as `opening:{index}` prisms,
/// clipped to `band` when given.
pub(super) fn push_opening_ops(
    body: &mut CaseIR,
    openings: &[CaseOpening],
    band: Option<(f64, f64)>,
) {
    let mut index = 0;
    for opening in openings {
        let span = match band {
            Some((lo, hi)) => clip_z(opening, lo, hi),
            None => Some((opening.z, opening.z + opening.height)),
        };
        let Some((z_min, z_max)) = span else {
            continue;
        };
        let ops = &mut body.body.ops;
        ops.push(BodyOp::SubtractPrism {
            id: format!("opening:{index}:{}", ops.len()),
            ring: ExactRing::from_polygon(&opening.points),
            z_min,
            z_max,
            semantic: None,
        });
        index += 1;
    }
}

/// Pure single-pass middle-frame ring builder (outer perimeter + inward `-wall_thickness` cutout).
pub(super) fn build_middle_frame(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    let config = ctx.config;
    let revision = ctx.document.revision;
    let frame_z = ctx.datums.floor_z;
    let frame_thickness = config.plate_to_pcb - frame_z;
    let cavity_corner_radius = dfm::cavity_corner_radius(config, "middle-frame", frame_thickness);
    let outer_only_raw: Vec<Contour> = ctx
        .frame_contours
        .iter()
        .filter(|contour| !contour.hole)
        .cloned()
        .collect();
    let outer_contours =
        cnc_body_contours(config, revision, outer_only_raw, cavity_corner_radius, out);
    let mut holes = Vec::new();
    for outer in &outer_contours {
        let region_holes = match crate::case::offset_polygon(
            &outer.points,
            -config.wall_thickness,
            "middle-frame",
        ) {
            Ok(rings) => rings,
            Err(message) => {
                push_issue(
                    out,
                    "middle-frame-preparation",
                    Severity::Error,
                    &message,
                    vec!["middle-frame".into()],
                );
                return;
            }
        };
        // Sampled fillets keep the frame's legacy faceted window walls.
        let final_holes = if let Some(radius) = cavity_corner_radius
            && !region_holes.is_empty()
        {
            crate::case::fillet_profile(&outer.points, &region_holes, radius)
                .map_or(region_holes, |(_, rounded)| rounded)
        } else {
            region_holes
        };
        for points in final_holes {
            holes.push(Contour { hole: true, points });
        }
    }
    let mut rings = outer_contours;
    rings.extend(holes);

    let (manual, _) = enclosure_openings(ctx, false);
    let frame = flat_shell(
        ctx,
        "middle-frame",
        "Middle frame",
        BodyRole::MidLayer,
        frame_z,
        frame_thickness,
        rings,
    )
    .map(|mut frame| {
        frame.body.wall_thickness = Some(config.wall_thickness);
        push_opening_ops(&mut frame, &manual, None);
        frame
    });
    push_built(out, "middle-frame", frame);
    out.stack.push(MechanicalStackLayer {
        id: "middle-frame".into(),
        z: frame_z,
        thickness: frame_thickness,
    });
}

pub(super) fn push_spacer_bodies(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    for support in ctx.suspension_bosses {
        let (Some(diameter), Some(support_height)) = (support.boss_diameter, support.height) else {
            continue;
        };
        if support.kind != MountKind::Boss || support_height <= 0.0 {
            continue;
        }
        let ring = |d: f64, hole: bool| Contour {
            hole,
            points: crate::geometry2d::regular_polygon(support.at, d / 2.0, d / 2.0, 64, true),
        };
        let id = format!("spacer:{}", support.id);
        let spacer = flat_body(
            ctx,
            &id,
            &id,
            BodyRole::Spacer,
            ctx.datums.floor_z,
            support_height,
            vec![ring(diameter, false), ring(support.hole_diameter, true)],
        );
        push_built(out, &id, spacer);
        out.stack.push(MechanicalStackLayer {
            id,
            z: ctx.datums.floor_z,
            thickness: support_height,
        });
    }
}

pub(super) fn closure_joint(
    mount: &Mount,
    datums: &EnclosureDatums,
    clearance: f64,
    receiver_body_id: &str,
    pass_through_body_ids: Vec<String>,
    needs_pcb_hole: bool,
) -> JointSpec {
    let boss = mount.kind == MountKind::Boss;
    let height = if boss {
        mount.height.unwrap_or(0.0)
    } else {
        0.0
    };
    let pcb_keepout_diameter = mount
        .boss_diameter
        .map(|diameter| diameter + 2.0 * clearance);
    JointSpec {
        id: mount.id.clone(),
        kind: JointKind::ClosureScrew,
        at: mount.at,
        axis: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        },
        z_from: datums.floor_z,
        z_to: datums.floor_z + height,
        hole_diameter: mount.hole_diameter,
        boss_diameter: if boss { mount.boss_diameter } else { None },
        receiver_body_id: receiver_body_id.into(),
        pass_through_body_ids,
        needs_pcb_hole,
        pcb_keepout_diameter,
        hardware: None,
    }
}

pub(super) fn suspension_joint(
    mount: &Mount,
    kind: JointKind,
    datums: &EnclosureDatums,
    config: &MechanicalConfiguration,
) -> JointSpec {
    let z_to = if mount.kind == MountKind::Boss {
        match kind {
            JointKind::TrayStandoff => datums.pcb_bottom,
            _ => datums.plate_bottom,
        }
    } else {
        datums.floor_z
    };
    // Preserve the configured boss clearance on the PCB even for zero-standoff mounts
    // whose mechanical body feature downgraded to a plain hole.
    let pcb_keepout_diameter = config
        .mounts
        .iter()
        .find(|configured| configured.id == mount.id)
        .and_then(|configured| configured.boss_diameter)
        .or(mount.boss_diameter)
        .map(|diameter| diameter + 2.0 * config.clearance);
    JointSpec {
        id: mount.id.clone(),
        kind,
        at: mount.at,
        axis: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        },
        z_from: datums.floor_z,
        z_to,
        hole_diameter: mount.hole_diameter,
        boss_diameter: mount.boss_diameter,
        receiver_body_id: "bottom".into(),
        pass_through_body_ids: if kind == JointKind::RigidSupport {
            vec!["plate".into()]
        } else {
            Vec::new()
        },
        needs_pcb_hole: true,
        pcb_keepout_diameter,
        hardware: None,
    }
}

fn push_suspension_joints(
    ctx: &CompileContext<'_>,
    suspension_kind: JointKind,
    out: &mut CompiledEnclosure,
) {
    for mount in ctx.suspension_bosses {
        out.joints.push(suspension_joint(
            mount,
            suspension_kind,
            ctx.datums,
            ctx.config,
        ));
    }
}

pub(super) fn emit_suspension_and_closure_joints(
    ctx: &CompileContext<'_>,
    suspension_kind: JointKind,
    integrated: bool,
    has_middle_frame: bool,
    out: &mut CompiledEnclosure,
) {
    let mut pass_through = Vec::new();
    if !integrated {
        pass_through.push("plate".to_string());
        if has_middle_frame {
            pass_through.push("middle-frame".to_string());
        }
    }
    for closure in ctx.config.active_closure_mounts() {
        out.joints.push(closure_joint(
            &closure.mount,
            ctx.datums,
            ctx.config.clearance,
            "bottom",
            pass_through.clone(),
            true,
        ));
    }
    push_suspension_joints(ctx, suspension_kind, out);
    if integrated {
        for closure in ctx.config.active_closure_mounts() {
            out.joints.push(closure_joint(
                &closure.mount,
                ctx.datums,
                ctx.config.clearance,
                "plate",
                Vec::new(),
                false,
            ));
        }
    }
}

/// Monolithic tray joints: floor-post PCB standoffs only (a monolithic single-piece
/// tray has no upper shell to close, so shell closure joints are omitted).
pub(super) fn emit_tray_monolithic_joints(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    if ctx.config.active_closure_mounts().next().is_some() {
        push_issue(
            out,
            "tray-closure-mounts",
            Severity::Warning,
            "Monolithic tray cases have no upper shell; authored closure mounts are ignored in favor of PCB floor standoffs.",
            vec!["bottom".into()],
        );
    }
    push_suspension_joints(ctx, JointKind::TrayStandoff, out);
}

/// Wall height of a monolithic tray tub raised from the floor to the
/// configured rim top (not just the plate underside).
fn tray_rim_wall_height(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) -> f64 {
    let plate_top = ctx.datums.plate_top;
    let (profile, rim_height_mm) = match &ctx.config.architecture {
        EnclosureArchitecture::Tray {
            profile,
            rim_height_mm,
        } => (*profile, *rim_height_mm),
        _ => (TrayProfile::default(), None),
    };
    let default_top = match profile {
        TrayProfile::Recessed => TRAY_RECESSED_RIM_TOP_MM,
        TrayProfile::LowProfile => plate_top - 0.5,
    };
    let min_rim_top = plate_top - 0.5;
    let mut rim_top = default_top;
    if let Some(authored) = rim_height_mm {
        if authored.is_finite() && authored >= min_rim_top - 1e-6 {
            rim_top = authored;
        } else {
            push_issue(
                out,
                "tray-rim-height",
                Severity::Error,
                &format!(
                    "The tray rim height ({authored:.2} mm) must be at least {min_rim_top:.2} mm so the rim encloses the switch plate."
                ),
                vec!["bottom".into()],
            );
        }
    }
    (rim_top - ctx.datums.floor_z).max(0.0)
}

/// Cuts coaxial driver-access holes into the captive switch plate above each
/// tray floor post, so top-entry screws can be driven from above through the
/// plate into the PCB and standoffs. A hole is cut only when the full disc
/// lies inside plate material with a manufacturable web to the outline,
/// switch cutouts, and neighboring driver holes.
pub(super) fn add_tray_plate_driver_holes(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    use crate::geometry2d::{inside_outline, regular_polygon};
    let radius = TRAY_PLATE_DRIVER_HOLE_MM / 2.0;
    let web = dfm::minimum_web(ctx.config);
    let Some(index) = out
        .bodies
        .iter()
        .position(|entry| entry.body.is_flat_plate())
    else {
        return;
    };
    let plate = &out.bodies[index];
    let mut holes: Vec<(&Mount, Vec<Vec2>)> = Vec::new();
    let mut blocked_standoffs: Vec<String> = Vec::new();
    for mount in ctx
        .suspension_bosses
        .iter()
        .filter(|mount| mount.kind == MountKind::Boss)
    {
        if !inside_outline(mount.at, &plate.contours) {
            continue;
        }
        let clear_of_plate = plate.contours.iter().all(|ring| {
            crate::mechanical::keepouts::edge_distance(&ring.points, mount.at) > radius + web
        });
        let clear_of_holes = holes.iter().all(|(_, ring)| {
            crate::mechanical::keepouts::edge_distance(ring, mount.at) > 2.0 * radius + web
        });
        if !clear_of_plate || !clear_of_holes {
            blocked_standoffs.push(mount.id.clone());
            continue;
        }
        holes.push((mount, regular_polygon(mount.at, radius, radius, 64, true)));
    }
    if !blocked_standoffs.is_empty() {
        push_issue(
            out,
            "tray-driver-access",
            Severity::Warning,
            "One or more tray standoffs sit too close to plate cutouts for a coaxial driver-access hole; fasten the PCB to the tray before snapping switches into the plate, or move the standoff.",
            blocked_standoffs,
        );
    }
    let plate = &mut out.bodies[index];
    let z_min = plate.body.z.unwrap_or(0.0);
    let z_max = z_min + plate.body.thickness;
    for (mount, points) in holes {
        // The analytic cylinder cuts the plate; the sampled ring keeps the
        // plate profile (contours, FR4/DXF export) in step with it.
        let ops = &mut plate.body.ops;
        ops.push(BodyOp::SubtractCylinder {
            id: format!("driver-access:{}", mount.id),
            at: mount.at,
            radius,
            z_min,
            z_max,
            semantic: Some(FeatureSemantic::AccessHole),
        });
        let hole = Contour { hole: true, points };
        plate.contours.push(hole.clone());
        if let Some(current) = out.plate_contours.as_mut() {
            current.push(hole.clone());
        }
        if let Some(nominal) = out.nominal_plate_contours.as_mut() {
            nominal.push(hole);
        }
    }
}

pub(super) fn apply_opening_allowance(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    let mut staging =
        crate::mechanical::profiles::empty_assembly(ctx.document.revision, ctx.plate_contours);
    staging.case.bodies = std::mem::take(&mut out.bodies);
    // `apply_allowance` itself re-lowers the plate stock (flat extrusions
    // rebuilt, lid-like stock holes rewritten), so no second pass is needed.
    crate::mechanical_checks::apply_allowance(ctx.config, &mut staging);
    out.bodies = staging.case.bodies;
    out.plate_contours = Some(staging.plate_contours);
    out.nominal_plate_contours = Some(staging.nominal_plate_contours);
    out.diagnostics.extend(staging.diagnostics);
    out.generation_blocked |= staging.generation_blocked;
}

use crate::geometry::{BooleanOverlayRule, overlay_fixed_scale};
use crate::geometry2d::{paths, shapes_ref_to_contours};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PlateMount {
    Separate,
    Top,
    Bottom,
    Integrated,
}

pub(super) fn profile_overlay(
    subject: &[Contour],
    clip: &[Contour],
    rule: BooleanOverlayRule,
) -> Result<Vec<Contour>, String> {
    let shapes = overlay_fixed_scale(&paths(subject), &paths(clip), rule)?;
    Ok(shapes_ref_to_contours(&shapes))
}

pub(super) fn intersection(subject: &[Contour], clip: &[Contour]) -> Result<Vec<Contour>, String> {
    profile_overlay(subject, clip, BooleanOverlayRule::Intersect)
}

pub(super) fn difference(subject: &[Contour], clip: &[Contour]) -> Result<Vec<Contour>, String> {
    profile_overlay(subject, clip, BooleanOverlayRule::Difference)
}

pub(super) fn clip_z(opening: &CaseOpening, lo: f64, hi: f64) -> Option<(f64, f64)> {
    let lo = opening.z.max(lo);
    let hi = (opening.z + opening.height).min(hi);
    (hi > lo).then_some((lo, hi))
}

pub fn outer_rings(contours: &[Contour]) -> Vec<Contour> {
    contours.iter().filter(|ring| !ring.hole).cloned().collect()
}

pub fn inset_windows(outer: &[Contour], inset: f64, id: &str) -> Result<Vec<Contour>, String> {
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

/// Windows are already clipped to the interior. Keep the shared exterior coordinates
/// verbatim, including when a window contains a solid blocker island.
pub fn frame_profile(outer: &[Contour], windows: &[Contour]) -> Vec<Contour> {
    let mut contours = outer.to_vec();
    contours.extend(windows.iter().cloned().map(|mut ring| {
        ring.hole = !ring.hole;
        ring
    }));
    contours
}

pub fn cut_window(windows: &[Contour], points: Vec<Vec2>) -> Result<Vec<Contour>, String> {
    difference(windows, &[solid_contour(points)])
}

/// Reserve a connected pad wherever a fastener would otherwise land in a window.
/// The pad reaches the nearest edge so a window never leaves a loose island at a
/// bolt. Bridging is only for a pad that is not solidly joined to frame material:
/// a pad overlapping the frame by at least `min_web` needs just its disc cut from
/// the window, otherwise the bridge tab stretches across the opening (further
/// still once bezel overhang moves the window edge inboard), defeating the
/// coverage the overhang asks for.
pub fn reserve_fastener_material(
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

pub fn connected_pad(at: Vec2, radius: f64, bridge_to: &[Contour]) -> Vec<Vec2> {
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

pub fn solid_contour(points: Vec<Vec2>) -> Contour {
    Contour {
        points,
        hole: false,
    }
}

/// Build bridged keycap windows for a [`BlockerSpec`], clipped to `cavity` and
/// punched by any explicit `blocked_regions`. Shared by two-piece and gasket
/// compilers so both respect the `top-case` `min_web` bridge erosion rule.
pub(crate) fn blocker_windows(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    blocker: &BlockerSpec,
    cavity: &[Contour],
) -> Result<Vec<Contour>, String> {
    // Keycap windows on a standard pitch leave webs far thinner than the
    // top case can print (19 mm windows on a 19.05 mm pitch leave 0.05 mm).
    // Grow each window by half the minimum web, union, then shrink back, so
    // neighbours closer than that web share one opening instead of a sliver.
    let bridge = dfm::process_profile(config, "top-case").map_or(0.8, |profile| {
        dfm::DfmRuleSet::for_profile(profile).min_web.0
    });
    let mut windows: Vec<Contour> = Vec::new();
    let mut bounds: Option<(Vec2, Vec2)> = None;
    if let Some(board) = document
        .boards
        .iter()
        .find(|board| board.id == config.board_id)
    {
        for part in document
            .parts
            .iter()
            .filter(|part| board.part_ids.contains(&part.id))
        {
            let Some(definition) = document
                .definitions
                .iter()
                .find(|definition| definition.id == part.definition_id)
            else {
                continue;
            };
            if !crate::mechanical::profiles::is_switch_position(part, definition) {
                continue;
            }
            let size = part
                .keycap
                .or(definition.keycap)
                .unwrap_or(Vec2 { x: 18.0, y: 18.0 });
            let gap = 2.0 * blocker.gap_mm + bridge;
            let points = crate::geometry2d::centered_rect(Vec2 {
                x: size.x + gap,
                y: size.y + gap,
            })
            .map(|point| crate::geometry::part_to_world(point, &part.pose, part.side.clone()))
            .to_vec();
            let (lo, hi) = crate::geometry2d::points_bounds(&points);
            let disjoint = match bounds {
                Some((blo, bhi)) => hi.x < blo.x || lo.x > bhi.x || hi.y < blo.y || lo.y > bhi.y,
                None => true,
            };
            if disjoint {
                windows.push(solid_contour(points));
            } else {
                windows = crate::geometry2d::overlay_contours(
                    &windows,
                    &[solid_contour(points)],
                    crate::geometry2d::BooleanOverlayRule::Union,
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
pub(super) fn erode_windows(windows: &[Contour], amount: f64) -> Result<Vec<Contour>, String> {
    let (mut openings, mut islands) = (Vec::new(), Vec::new());
    for ring in windows {
        let points = crate::geometry2d::as_ccw(ring.points.clone());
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
