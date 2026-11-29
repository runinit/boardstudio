//! Pure Enclosure Architecture Compiler trait, dispatch, and shared stage helpers.
use super::datums::EnclosureDatums;
use super::dfm;
use super::joints::{JointKind, JointSpec};
use super::keepouts::KeepoutMap;
use super::plate_case_ir;
use super::ports::AutoPort;
use super::stack::build_stack;
use crate::model::*;
use std::collections::BTreeMap;

mod gasket;
mod rigid;
mod tray;

pub(super) struct CompileContext<'a> {
    pub(super) document: &'a ProjectDoc,
    pub(super) config: &'a MechanicalConfiguration,
    pub(super) contours: &'a [Contour],
    pub(super) plate_contours: &'a [Contour],
    pub(super) frame_contours: &'a [Contour],
    pub(super) plate_foam_contours: &'a [Contour],
    pub(super) bottom_foam_contours: &'a [Contour],
    pub(super) profile_openings: &'a [CaseOpening],
    pub(super) auto_openings: &'a [AutoPort],
    pub(super) component_volumes: &'a [(String, CaseOpening)],
    pub(super) keepouts: &'a KeepoutMap,
    pub(super) datums: &'a EnclosureDatums,
    pub(super) suspension_bosses: &'a [Mount],
}

#[derive(Default)]
pub(super) struct CompiledEnclosure {
    pub(super) bodies: Vec<CaseIR>,
    pub(super) stack: Vec<MechanicalStackLayer>,
    pub(super) joints: Vec<JointSpec>,
    pub(super) diagnostics: Vec<Finding>,
    pub(super) generated_hardware: Vec<MechanicalHardwareSpecification>,
    pub(super) generated_materials: Vec<MechanicalMaterialSpecification>,
    pub(super) gasket_supports: Vec<MechanicalGasketSupport>,
    pub(super) gasket_tracks: Vec<MechanicalGasketTrack>,
    pub(super) suggested_mounts: Option<Vec<Mount>>,
    pub(super) plate_contours: Option<Vec<Contour>>,
    pub(super) nominal_plate_contours: Option<Vec<Contour>>,
    pub(super) generation_blocked: bool,
}

pub(super) trait ArchitectureCompiler {
    #[allow(dead_code)]
    fn name(&self) -> &'static str;
    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure;
}

pub(super) fn select_compiler(config: &MechanicalConfiguration) -> Box<dyn ArchitectureCompiler> {
    match &config.architecture {
        Some(EnclosureArchitecture::Tray) => Box::new(tray::TrayCompiler),
        Some(EnclosureArchitecture::Rigid { .. }) => Box::new(rigid::RigidCompiler {
            pending_architecture: None,
        }),
        Some(EnclosureArchitecture::Gasket { style, .. }) => {
            Box::new(gasket::GasketCompiler { style: *style })
        }
        Some(EnclosureArchitecture::TopMount { .. }) => Box::new(rigid::RigidCompiler {
            pending_architecture: Some("top-mount"),
        }),
        Some(EnclosureArchitecture::BottomMount { .. }) => Box::new(rigid::RigidCompiler {
            pending_architecture: Some("bottom-mount"),
        }),
        Some(EnclosureArchitecture::IntegratedPlate { .. }) => Box::new(rigid::RigidCompiler {
            pending_architecture: Some("integrated-plate"),
        }),
        Some(EnclosureArchitecture::Sandwich { .. }) => Box::new(rigid::RigidCompiler {
            pending_architecture: Some("sandwich"),
        }),
        Some(EnclosureArchitecture::TwoPiece { .. }) => Box::new(rigid::RigidCompiler {
            pending_architecture: Some("two-piece"),
        }),
        None => match config.mount {
            MechanicalMount::Tray => Box::new(tray::TrayCompiler),
            MechanicalMount::Rigid => Box::new(rigid::RigidCompiler {
                pending_architecture: None,
            }),
            MechanicalMount::Gasket => Box::new(gasket::GasketCompiler {
                style: GasketStyle::PoronStrip,
            }),
        },
    }
}

pub(super) fn is_gasket_architecture(config: &MechanicalConfiguration) -> bool {
    matches!(
        config.architecture,
        Some(EnclosureArchitecture::Gasket { .. })
    ) || (config.architecture.is_none() && config.mount == MechanicalMount::Gasket)
}

pub(super) fn is_tray_architecture(config: &MechanicalConfiguration) -> bool {
    matches!(config.architecture, Some(EnclosureArchitecture::Tray))
        || (config.architecture.is_none() && config.mount == MechanicalMount::Tray)
}

pub(super) fn effective_rigid_flags(config: &MechanicalConfiguration) -> (bool, bool, bool) {
    match &config.architecture {
        Some(EnclosureArchitecture::Rigid {
            integrated_plate_frame,
            bottom_style,
            middle_frame,
        }) => {
            let sheet = bottom_style
                .as_ref()
                .map(|style| {
                    *style == MechanicalBottomStyle::Sheet
                        || config.part_processes.iter().flatten().any(|process| {
                            process.part_id == "bottom"
                                && matches!(
                                    process.method,
                                    PlateMethod::PcbFr4 | PlateMethod::CutSheet
                                )
                        })
                })
                .unwrap_or_else(|| super::rules::uses_sheet_bottom(config));
            (*integrated_plate_frame, sheet, *middle_frame)
        }
        Some(EnclosureArchitecture::IntegratedPlate { .. }) => (
            true,
            super::rules::uses_sheet_bottom(config),
            config.middle_frame.unwrap_or(false),
        ),
        _ => (
            config.integrated_plate_frame,
            super::rules::uses_sheet_bottom(config),
            config.middle_frame.unwrap_or(false),
        ),
    }
}

fn push_issue(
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

fn cnc_body_contours(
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
    match super::expanded_outline(&contours, relief, revision) {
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

fn enclosure_openings(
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

fn build_base_enclosure(
    ctx: &CompileContext<'_>,
    is_gasket: bool,
    integrated: bool,
    sheet_bottom: bool,
    middle_frame: bool,
    out: &mut CompiledEnclosure,
) {
    let config = ctx.config;
    let datums = ctx.datums;
    let revision = ctx.document.revision;
    let board_id = config.board_id.clone();

    out.stack.extend(build_stack(
        config,
        datums.pcb_bottom,
        datums.bottom_foam_z,
        datums.battery_z,
        datums.battery_height,
        datums.bottom_z,
    ));

    validate_sheet_and_middle_frame(integrated, sheet_bottom, middle_frame, out);

    for (id, role, kind, z, thickness, body_contours) in [
        (
            "plate",
            BodyRole::Plate,
            if integrated {
                CaseKind::Lid
            } else {
                CaseKind::Plate
            },
            if integrated {
                datums.bottom_z + config.bottom_thickness
            } else {
                config.plate_to_pcb
            },
            config.plate_thickness,
            ctx.plate_contours.to_vec(),
        ),
        (
            "bottom",
            BodyRole::BottomCase,
            if integrated || sheet_bottom {
                CaseKind::Plate
            } else {
                CaseKind::Tray
            },
            datums.bottom_z,
            config.bottom_thickness,
            ctx.frame_contours.to_vec(),
        ),
        (
            "plate-foam",
            BodyRole::Foam,
            CaseKind::Plate,
            datums.plate_foam_z,
            config.plate_foam_thickness,
            ctx.plate_foam_contours.to_vec(),
        ),
        (
            "bottom-foam",
            BodyRole::Foam,
            CaseKind::Plate,
            datums.bottom_foam_z,
            config.bottom_foam_thickness,
            ctx.bottom_foam_contours.to_vec(),
        ),
    ] {
        if thickness <= 0.0 {
            continue;
        }
        let wall_height = (kind != CaseKind::Plate || (id == "bottom" && !integrated)).then(|| {
            config.plate_to_pcb
                - datums.floor_z
                - if is_gasket {
                    config.gasket_travel.unwrap_or(0.0)
                } else {
                    0.0
                }
        });
        let cavity_corner_radius = wall_height
            .filter(|_| kind != CaseKind::Plate)
            .and_then(|height| dfm::cavity_corner_radius(config, id, height));
        let body_contours =
            cnc_body_contours(config, revision, body_contours, cavity_corner_radius, out);
        let (openings, feature_semantics) =
            if (id == "bottom" && !integrated) || (id == "plate" && integrated) {
                let (openings, semantics) = enclosure_openings(ctx, !sheet_bottom || integrated);
                (Some(openings), semantics)
            } else {
                (None, BTreeMap::new())
            };

        out.bodies.push(CaseIR {
            revision,
            contours: body_contours,
            body: CaseBody {
                role: Some(role),
                feature_semantics,
                features: None,
                openings,
                id: id.into(),
                name: id.into(),
                board_id: board_id.clone(),
                kind,
                thickness,
                clearance: 0.0,
                material_id: None,
                z: Some(z),
                wall_height,
                wall_thickness: Some(config.wall_thickness),
                mounts: Some(Vec::new()),
                cavity_corner_radius,
                pcb_source: None,
                gasket: None,
                ..CaseBody::default()
            },
        });
    }

    if sheet_bottom && middle_frame && !integrated {
        build_middle_frame(ctx, out);
    }
}

fn fillet_ring_points(points: &[Vec2], radius: f64) -> Vec<Vec2> {
    const CASE_CHORD_ERROR_MM: f64 = 0.005;
    if points.len() < 3 || radius <= 0.0 {
        return points.to_vec();
    }
    let mut out = Vec::new();
    let count = points.len();
    for i in 0..count {
        let p = points[i];
        let prev = points[(i + count - 1) % count];
        let next = points[(i + 1) % count];
        let a = Vec2 {
            x: prev.x - p.x,
            y: prev.y - p.y,
        };
        let b = Vec2 {
            x: next.x - p.x,
            y: next.y - p.y,
        };
        let la = a.x.hypot(a.y);
        let lb = b.x.hypot(b.y);
        if la <= 1e-9 || lb <= 1e-9 {
            continue;
        }
        let u = [a.x / la, a.y / la];
        let v = [b.x / lb, b.y / lb];
        let theta = (u[0] * v[0] + u[1] * v[1]).clamp(-1.0, 1.0).acos();
        if (std::f64::consts::PI - theta).abs() < 1e-6 || (theta / 2.0).sin().abs() < 1e-9 {
            out.push(p);
            continue;
        }
        let requested = radius / (theta / 2.0).tan();
        let tangent = requested.min(la * 0.45).min(lb * 0.45);
        let start = [p.x + u[0] * tangent, p.y + u[1] * tangent];
        let end = [p.x + v[0] * tangent, p.y + v[1] * tangent];
        let r = tangent * (theta / 2.0).tan();
        let bisector = [u[0] + v[0], u[1] + v[1]];
        let l = bisector[0].hypot(bisector[1]);
        if l <= 1e-9 || r <= 1e-9 {
            out.push(p);
            continue;
        }
        let center = [
            p.x + bisector[0] / l * r / (theta / 2.0).sin(),
            p.y + bisector[1] / l * r / (theta / 2.0).sin(),
        ];
        let a0 = (start[1] - center[1]).atan2(start[0] - center[0]);
        let a1 = (end[1] - center[1]).atan2(end[0] - center[0]);
        let mut sweep = a1 - a0;
        while sweep > std::f64::consts::PI {
            sweep -= std::f64::consts::TAU;
        }
        while sweep < -std::f64::consts::PI {
            sweep += std::f64::consts::TAU;
        }
        let step = 2.0 * (1.0 - CASE_CHORD_ERROR_MM / r).clamp(-1.0, 1.0).acos();
        let segments = ((sweep.abs() / step).ceil() as usize).max(1);
        for j in 0..=segments {
            let angle = a0 + sweep * j as f64 / segments as f64;
            out.push(Vec2 {
                x: center[0] + r * angle.cos(),
                y: center[1] + r * angle.sin(),
            });
        }
    }
    out.dedup();
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}

fn fillet_inner_cavities(
    outer_contours: &[Contour],
    inner: Vec<Contour>,
    radius: f64,
) -> Vec<Contour> {
    let Some(first_outer) = outer_contours.first() else {
        return inner;
    };
    let outer_path: Vec<[f64; 2]> = first_outer.points.iter().map(|p| [p.x, p.y]).collect();
    for attempt in 0..8 {
        let r = radius * 0.5_f64.powi(attempt);
        let rounded: Vec<Contour> = inner
            .iter()
            .map(|c| Contour {
                hole: true,
                points: fillet_ring_points(&c.points, r),
            })
            .collect();
        let holes_paths: Vec<Vec<[f64; 2]>> = rounded
            .iter()
            .map(|c| c.points.iter().map(|p| [p.x, p.y]).collect())
            .collect();
        if boardstudio_contracts::normalize_case_profile_region(&outer_path, &holes_paths).is_ok() {
            return rounded;
        }
    }
    inner
}

/// Pure single-pass middle-frame ring builder (outer perimeter + inward `-wall_thickness` cutout),
/// replacing the former clone-bottom / CaseKind::Tray / case::prepare / mutate-to-Plate hack.
pub(super) fn build_middle_frame(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    let config = ctx.config;
    let revision = ctx.document.revision;
    let frame_z = ctx.datums.bottom_z + config.bottom_thickness;
    let frame_thickness = config.plate_to_pcb - ctx.datums.bottom_z - config.bottom_thickness;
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
        let Some(inner_points) = crate::case::offset_opening(&outer.points, -config.wall_thickness)
        else {
            push_issue(
                out,
                "middle-frame-preparation",
                Severity::Error,
                "Middle frame wall thickness collapses or splits the inner frame cavity.",
                vec!["middle-frame".into()],
            );
            return;
        };
        holes.push(Contour {
            hole: true,
            points: inner_points,
        });
    }
    if let Some(radius) = cavity_corner_radius {
        holes = fillet_inner_cavities(&outer_contours, holes, radius);
    }
    let mut rings = outer_contours;
    rings.extend(holes);

    let (openings, feature_semantics) = enclosure_openings(ctx, true);
    out.bodies.push(CaseIR {
        revision,
        contours: rings,
        body: CaseBody {
            role: Some(BodyRole::MidLayer),
            feature_semantics,
            features: None,
            openings: Some(openings),
            id: "middle-frame".into(),
            name: "Middle frame".into(),
            board_id: config.board_id.clone(),
            kind: CaseKind::Plate,
            thickness: frame_thickness,
            clearance: 0.0,
            material_id: None,
            z: Some(frame_z),
            wall_height: None,
            wall_thickness: Some(config.wall_thickness),
            mounts: Some(Vec::new()),
            cavity_corner_radius,
            pcb_source: None,
            gasket: None,
            ..CaseBody::default()
        },
    });
    out.stack.push(MechanicalStackLayer {
        id: "middle-frame".into(),
        z: frame_z,
        thickness: frame_thickness,
    });
}

fn push_spacer_bodies(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    let revision = ctx.document.revision;
    let config = ctx.config;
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
        let mut spacer = plate_case_ir(
            revision,
            &id,
            &id,
            &config.board_id,
            Some(ctx.datums.floor_z),
            support_height,
            vec![ring(diameter, false), ring(support.hole_diameter, true)],
        );
        spacer.body.role = Some(BodyRole::Spacer);
        out.bodies.push(spacer);
        out.stack.push(MechanicalStackLayer {
            id,
            z: ctx.datums.floor_z,
            thickness: support_height,
        });
    }
}

fn closure_joint(
    mount: &Mount,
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
    JointSpec {
        id: mount.id.clone(),
        kind: JointKind::ClosureScrew,
        at: mount.at,
        axis: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        },
        z_from: 0.0,
        z_to: height,
        hole_diameter: mount.hole_diameter,
        boss_diameter: if boss { mount.boss_diameter } else { None },
        receiver_body_id: receiver_body_id.into(),
        pass_through_body_ids,
        needs_pcb_hole,
    }
}

fn suspension_joint(mount: &Mount, kind: JointKind, datums: &EnclosureDatums) -> JointSpec {
    let z_to = if mount.kind == MountKind::Boss {
        match kind {
            JointKind::TrayStandoff => datums.pcb_bottom,
            _ => datums.plate_bottom,
        }
    } else {
        datums.floor_z
    };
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
    }
}

fn emit_suspension_and_closure_joints(
    ctx: &CompileContext<'_>,
    suspension_kind: JointKind,
    integrated: bool,
    has_middle_frame: bool,
    out: &mut CompiledEnclosure,
) {
    let closures = ctx.config.closure_mounts.iter().flatten();
    if integrated {
        for mount in closures.clone() {
            out.joints
                .push(closure_joint(mount, "bottom", Vec::new(), true));
        }
        for mount in ctx.suspension_bosses {
            out.joints
                .push(suspension_joint(mount, suspension_kind, ctx.datums));
        }
        for mount in closures {
            out.joints
                .push(closure_joint(mount, "plate", Vec::new(), false));
        }
    } else {
        let mut pass_through = vec!["plate".to_string()];
        if has_middle_frame {
            pass_through.push("middle-frame".to_string());
        }
        for mount in closures {
            out.joints
                .push(closure_joint(mount, "bottom", pass_through.clone(), true));
        }
        for mount in ctx.suspension_bosses {
            out.joints
                .push(suspension_joint(mount, suspension_kind, ctx.datums));
        }
    }
}

fn apply_opening_allowance(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    let mut staging = super::empty_assembly(ctx.document.revision, ctx.plate_contours);
    staging.case.bodies = std::mem::take(&mut out.bodies);
    crate::mechanical_checks::apply_allowance(ctx.config, &mut staging);
    out.bodies = staging.case.bodies;
    out.plate_contours = Some(staging.plate_contours);
    out.nominal_plate_contours = Some(staging.nominal_plate_contours);
    out.diagnostics.extend(staging.diagnostics);
    out.generation_blocked |= staging.generation_blocked;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;

    #[test]
    fn select_compiler_prefers_architecture_over_legacy_mount_and_falls_back_when_none() {
        let mut cfg = config();
        cfg.mount = MechanicalMount::Rigid;
        cfg.architecture = None;
        assert_eq!(select_compiler(&cfg).name(), "rigid");

        cfg.mount = MechanicalMount::Tray;
        assert_eq!(select_compiler(&cfg).name(), "tray");

        cfg.mount = MechanicalMount::Gasket;
        assert_eq!(select_compiler(&cfg).name(), "gasket");

        // Explicit architecture overrides legacy mount.
        cfg.mount = MechanicalMount::Rigid;
        cfg.architecture = Some(EnclosureArchitecture::Tray);
        assert_eq!(select_compiler(&cfg).name(), "tray");

        cfg.architecture = Some(EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            two_piece: None,
        });
        assert_eq!(select_compiler(&cfg).name(), "gasket");

        cfg.mount = MechanicalMount::Tray;
        cfg.architecture = Some(EnclosureArchitecture::Rigid {
            integrated_plate_frame: false,
            bottom_style: None,
            middle_frame: false,
        });
        assert_eq!(select_compiler(&cfg).name(), "rigid");

        cfg.architecture = Some(EnclosureArchitecture::TopMount {
            two_piece: TwoPieceSpec {
                bezel_top_height: 5.0,
                bezel_margin: 2.0,
                parting_seam_z: None,
                lip: None,
                blocker: None,
            },
        });
        assert_eq!(select_compiler(&cfg).name(), "rigid-pending");
    }
}
