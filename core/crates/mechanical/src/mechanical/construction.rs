//! Body construction and final assembly of the resolved layer stack.

use super::{MechanicalResolver, dfm, gasket, plate_case_ir};
use crate::model::*;

pub(super) struct ConstructionGeometry<'a> {
    pub(super) plate_contours: Vec<Contour>,
    pub(super) frame_contours: Vec<Contour>,
    pub(super) plate_foam_contours: Vec<Contour>,
    pub(super) bottom_foam_contours: Vec<Contour>,
    pub(super) profile_openings: Vec<CaseOpening>,
    pub(super) auto_openings: &'a [super::ports::AutoPort],
    pub(super) suspension_bosses: Vec<Mount>,
    pub(super) bottom_z: f64,
    pub(super) bottom_foam_z: f64,
    pub(super) floor_z: f64,
    pub(super) support_height: f64,
}

pub(super) struct ConstructedBodies {
    pub(super) bodies: Vec<CaseIR>,
    pub(super) stack: Vec<MechanicalStackLayer>,
}

pub(super) fn construct_bodies(
    resolver: &mut MechanicalResolver<'_>,
    geometry: ConstructionGeometry<'_>,
) -> ConstructedBodies {
    let revision = resolver.document.revision;
    let config = resolver.config;
    let ConstructionGeometry {
        plate_contours,
        frame_contours,
        plate_foam_contours,
        bottom_foam_contours,
        profile_openings,
        auto_openings,
        suspension_bosses,
        bottom_z,
        bottom_foam_z,
        floor_z,
        support_height,
    } = geometry;
    let mut bodies: Vec<CaseIR> = Vec::new();
    let mut stack = Vec::new();
    let board_id = config.board_id.clone();
    let sheet_bottom = uses_sheet_bottom(config);

    if sheet_bottom && !config.middle_frame.unwrap_or(false) && !config.integrated_plate_frame {
        resolver.issue(
            "sheet-enclosure",
            Severity::Warning,
            "A sheet bottom without a middle frame leaves the assembly sides open.",
            vec!["bottom".into()],
        );
    }
    if config.middle_frame.unwrap_or(false) && (!sheet_bottom || config.integrated_plate_frame) {
        resolver.issue(
            "middle-frame-configuration",
            Severity::Error,
            "A separate middle frame requires a sheet bottom and a separate plate.",
            vec!["middle-frame".into()],
        );
    }
    let frame_outer = frame_contours.clone();
    // The internal gasket closes through the bottom and its own retainer.
    // Its screws sit outside the suspended plate and separate middle frame.
    let mating_closures = config
        .closure_mounts
        .iter()
        .flatten()
        .filter(|_| config.mount != MechanicalMount::Gasket);
    for (id, role, kind, z, thickness, body_contours) in [
        (
            "plate",
            BodyRole::Plate,
            if config.integrated_plate_frame {
                CaseKind::Lid
            } else {
                CaseKind::Plate
            },
            if config.integrated_plate_frame {
                bottom_z + config.bottom_thickness
            } else {
                config.plate_to_pcb
            },
            config.plate_thickness,
            plate_contours,
        ),
        (
            "bottom",
            BodyRole::BottomCase,
            if config.integrated_plate_frame || sheet_bottom {
                CaseKind::Plate
            } else {
                CaseKind::Tray
            },
            bottom_z,
            config.bottom_thickness,
            frame_contours,
        ),
        (
            "plate-foam",
            BodyRole::Foam,
            CaseKind::Plate,
            0.0,
            config.plate_foam_thickness,
            plate_foam_contours,
        ),
        (
            "bottom-foam",
            BodyRole::Foam,
            CaseKind::Plate,
            bottom_foam_z,
            config.bottom_foam_thickness,
            bottom_foam_contours,
        ),
    ] {
        if thickness <= 0.0 {
            continue;
        }
        let wall_height = (kind != CaseKind::Plate
            || (id == "bottom" && !config.integrated_plate_frame))
            .then(|| {
                config.plate_to_pcb
                    - floor_z
                    - if config.mount == MechanicalMount::Gasket {
                        config.gasket_travel.unwrap_or(0.0)
                    } else {
                        0.0
                    }
            });
        let cavity_corner_radius = wall_height
            .filter(|_| kind != CaseKind::Plate)
            .and_then(|height| dfm::cavity_corner_radius(config, id, height));
        let body_contours = cnc_body_contours(resolver, body_contours, cavity_corner_radius);
        let mut feature_semantics = std::collections::BTreeMap::new();
        let openings = if (id == "bottom" && !config.integrated_plate_frame)
            || (id == "plate" && config.integrated_plate_frame)
        {
            let mut openings: Vec<CaseOpening> = config
                .openings
                .iter()
                .flatten()
                .map(MechanicalOpening::as_case_opening)
                .collect();
            openings.extend(profile_openings.clone());
            if !sheet_bottom || config.integrated_plate_frame {
                for port in auto_openings {
                    let idx = openings.len();
                    openings.push(port.opening.clone());
                    feature_semantics.insert(format!("opening:{idx}"), FeatureSemantic::PortCutout);
                }
            }
            Some(openings)
        } else {
            None
        };
        bodies.push(CaseIR {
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
                mounts: Some(if id == "bottom" {
                    let mut mounts = config.closure_mounts.clone().unwrap_or_default();
                    mounts.extend(suspension_bosses.clone());
                    mounts
                } else if id == "plate" {
                    let mut mounts: Vec<Mount> = config
                        .mounts
                        .iter()
                        .filter(|_| config.mount == MechanicalMount::Rigid)
                        .map(|mount| {
                            let mut hole = mount.clone();
                            hole.kind = MountKind::Hole;
                            hole.height = None;
                            hole.boss_diameter = None;
                            hole
                        })
                        .collect();
                    mounts.extend(mating_closures.clone().map(|mount| {
                        let mut mating = mount.clone();
                        if !config.integrated_plate_frame {
                            mating.kind = MountKind::Hole;
                            mating.height = None;
                            mating.boss_diameter = None;
                        }
                        mating
                    }));
                    mounts
                } else {
                    vec![]
                }),
                cavity_corner_radius,
                pcb_source: None,
                gasket: None,
                ..CaseBody::default()
            },
        });
    }
    if sheet_bottom
        && config.middle_frame.unwrap_or(false)
        && !config.integrated_plate_frame
        && let Some(bottom) = bodies.iter().find(|body| body.body.id == "bottom")
    {
        let mut frame = bottom.clone();
        let frame_openings = frame.body.openings.get_or_insert_with(Vec::new);
        for port in auto_openings {
            let idx = frame_openings.len();
            frame_openings.push(port.opening.clone());
            frame
                .body
                .feature_semantics
                .insert(format!("opening:{idx}"), FeatureSemantic::PortCutout);
        }
        frame.body.id = "middle-frame".into();
        frame.body.name = "Middle frame".into();
        frame.body.role = Some(BodyRole::MidLayer);
        frame.body.kind = CaseKind::Tray;
        frame.body.wall_height = Some(config.plate_to_pcb - bottom_z - config.bottom_thickness);
        frame.body.cavity_corner_radius = frame
            .body
            .wall_height
            .and_then(|height| dfm::cavity_corner_radius(config, "middle-frame", height));
        frame.contours = cnc_body_contours(resolver, frame_outer, frame.body.cavity_corner_radius);
        frame.body.mounts = Some(
            mating_closures
                .map(|mount| {
                    let mut hole = mount.clone();
                    hole.kind = MountKind::Hole;
                    hole.boss_diameter = None;
                    hole.height = None;
                    hole
                })
                .collect(),
        );
        match crate::case::prepare(&CaseAssemblyIR {
            revision,
            bodies: vec![frame.clone()],
        }) {
            Ok(prepared) => {
                let mut rings = Vec::new();
                for region in &prepared.bodies[0].regions {
                    rings.push(Contour {
                        hole: false,
                        points: region.outer.clone(),
                    });
                    rings.extend(region.cavities.iter().map(|points| Contour {
                        hole: true,
                        points: points.clone(),
                    }));
                }
                let frame_z = bottom_z + config.bottom_thickness;
                frame.contours = rings;
                frame.body.kind = CaseKind::Plate;
                frame.body.z = Some(frame_z);
                frame.body.thickness = config.plate_to_pcb - bottom_z - config.bottom_thickness;
                frame.body.wall_height = None;
                frame.body.gasket = None;
                stack.push(MechanicalStackLayer {
                    id: "middle-frame".into(),
                    z: frame_z,
                    thickness: frame.body.thickness,
                });
                bodies.push(frame);
            }
            Err(message) => resolver.issue(
                "middle-frame-preparation",
                Severity::Error,
                &message,
                vec!["middle-frame".into()],
            ),
        }
    }
    if sheet_bottom {
        if let Some(bottom) = bodies.iter_mut().find(|body| body.body.id == "bottom") {
            for mount in bottom.body.mounts.iter_mut().flatten() {
                mount.kind = MountKind::Hole;
                mount.boss_diameter = None;
                mount.height = None;
            }
        }
        for support in &suspension_bosses {
            let Some(diameter) = support.boss_diameter else {
                continue;
            };
            let ring = |diameter: f64, hole: bool| Contour {
                hole,
                points: crate::geometry2d::regular_polygon(
                    support.at,
                    diameter / 2.0,
                    diameter / 2.0,
                    64,
                    true,
                ),
            };
            let id = format!("spacer:{}", support.id);
            let mut spacer = plate_case_ir(
                revision,
                &id,
                &id,
                &config.board_id,
                Some(floor_z),
                support_height,
                vec![ring(diameter, false), ring(support.hole_diameter, true)],
            );
            spacer.body.role = Some(BodyRole::Spacer);
            bodies.push(spacer);
            stack.push(MechanicalStackLayer {
                id,
                z: floor_z,
                thickness: support_height,
            });
        }
    }
    ConstructedBodies { bodies, stack }
}

pub(super) fn generate_gasket(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    result: &mut MechanicalAssembly,
    component_volumes: &[(String, CaseOpening)],
    keepouts: &super::keepouts::KeepoutMap,
    accepted_contours: &[Contour],
) {
    crate::mechanical_checks::apply_allowance(config, result);
    if config.mount == MechanicalMount::Gasket
        && !result.generation_blocked
        && let Err(message) = gasket::generate(
            document,
            config,
            result,
            component_volumes,
            keepouts,
            accepted_contours,
        )
    {
        result.generation_blocked = true;
        result.diagnostics.push(Finding {
            id: "mechanical:gasket-layout".into(),
            severity: Severity::Error,
            scope: Scope::Case,
            message,
            target_ids: vec!["plate".into()],
        });
    }
}

fn cnc_body_contours(
    resolver: &mut MechanicalResolver<'_>,
    contours: Vec<Contour>,
    radius: Option<f64>,
) -> Vec<Contour> {
    let clearance = resolver.config.clearance;
    let relief = dfm::cavity_clearance(clearance, radius) - clearance;
    if relief <= 0.0 {
        return contours;
    }
    match super::expanded_outline(&contours, relief, resolver.document.revision) {
        Ok(expanded) if expanded.len() == contours.len() => expanded,
        Ok(_) => {
            resolver.issue(
                "cnc-cavity-clearance",
                Severity::Error,
                "CNC corner clearance merges disconnected case regions.",
                vec![],
            );
            contours
        }
        Err(message) => {
            resolver.issue("cnc-cavity-clearance", Severity::Error, &message, vec![]);
            contours
        }
    }
}

pub(super) fn uses_sheet_bottom(config: &MechanicalConfiguration) -> bool {
    super::rules::uses_sheet_bottom(config)
}

pub(super) fn finalize_assembly(
    document: &ProjectDoc,
    contours: &[Contour],
    config: &MechanicalConfiguration,
    result: &mut MechanicalAssembly,
) {
    match crate::case::prepare(&result.case) {
        Ok(prepared) => {
            let (dfm_findings, quick_fixes) = dfm::check_with_fixes(config, result, &prepared);
            result.diagnostics.extend(dfm_findings);
            result.dfm_quick_fixes = quick_fixes;
            let (findings, markers) = crate::modules::case_findings(
                document,
                &config.board_id,
                &result.modules,
                &prepared,
            );
            result.generation_blocked |= !findings.is_empty();
            result.diagnostics.extend(findings);
            result.finding_markers.extend(markers);
        }
        Err(message) => {
            result.generation_blocked = true;
            result.diagnostics.push(Finding {
                id: "mechanical:case-preparation".into(),
                severity: Severity::Error,
                scope: Scope::Case,
                message,
                target_ids: vec![],
            });
        }
    }
    result.part_descriptors = result
        .case
        .bodies
        .iter()
        .map(|case_ir| part_descriptor_for_body(case_ir, config))
        .collect();
    result.pcb_mount_requirements =
        super::clearance::pcb_mount_requirements(document, contours, config);
    result.diagnostics.extend(crate::mechanical_checks::check(
        config,
        &result.plate_contours,
    ));
    result
        .diagnostics
        .extend(crate::mechanical_checks::check_specifications(
            config,
            &result.case,
        ));
    result.generation_blocked |= result
        .diagnostics
        .iter()
        .any(|d| d.severity == Severity::Error);
}

fn part_descriptor_for_body(case_ir: &CaseIR, config: &MechanicalConfiguration) -> PartDescriptor {
    use crate::mechanical::change::MechanicalDimension as D;
    let body = &case_ir.body;
    let role = body.effective_role();
    let label = match body.id.as_str() {
        "plate" => "Plate".to_string(),
        "bottom" => "Bottom case".to_string(),
        "top-case" => "Top case".to_string(),
        "middle-frame" => "Middle frame".to_string(),
        "plate-foam" => "Plate foam".to_string(),
        "bottom-foam" => "Bottom foam".to_string(),
        _ if !body.name.is_empty() && body.name != body.id => body.name.clone(),
        _ => role.default_label().to_string(),
    };
    let z_min = body.z.unwrap_or(0.0);
    let wall_height = if body.kind == CaseKind::Plate {
        0.0
    } else {
        body.wall_height.unwrap_or(0.0)
    };
    let z_max = z_min + body.thickness + wall_height;
    let process_configurable = super::rules::is_mechanical_process_target(&body.id);
    let preset_configurable = process_configurable && !role.is_soft_element();
    let thickness_configurable = super::rules::has_configurable_process_thickness(&body.id);
    let push_field = |fields: &mut Vec<PartFieldDescriptor>,
                      field: D,
                      field_label: &str,
                      value: f64,
                      min: f64| {
        fields.push(PartFieldDescriptor {
            field,
            label: field_label.to_string(),
            value,
            min,
            max: None,
            step: 0.1,
            unit: "mm".to_string(),
        });
    };
    let mut editable_fields = Vec::new();
    match role {
        BodyRole::Plate => {
            push_field(
                &mut editable_fields,
                D::PlateThickness,
                "Plate thickness",
                config.plate_thickness,
                0.001,
            );
        }
        BodyRole::Foam => match body.id.as_str() {
            "plate-foam" => push_field(
                &mut editable_fields,
                D::PlateFoamThickness,
                "Plate foam",
                config.plate_foam_thickness,
                0.0,
            ),
            "bottom-foam" => push_field(
                &mut editable_fields,
                D::BottomFoamThickness,
                "Bottom foam",
                config.bottom_foam_thickness,
                0.0,
            ),
            _ => {}
        },
        BodyRole::BottomCase => {
            push_field(
                &mut editable_fields,
                D::BottomThickness,
                "Bottom thickness",
                config.bottom_thickness,
                0.001,
            );
            push_field(
                &mut editable_fields,
                D::WallThickness,
                "Wall thickness",
                config.wall_thickness,
                0.001,
            );
            push_field(
                &mut editable_fields,
                D::Clearance,
                "Clearance",
                config.clearance,
                0.0,
            );
        }
        BodyRole::TopCase => {
            push_field(
                &mut editable_fields,
                D::WallThickness,
                "Wall thickness",
                config.wall_thickness,
                0.001,
            );
            push_field(
                &mut editable_fields,
                D::Clearance,
                "Clearance",
                config.clearance,
                0.0,
            );
        }
        _ => {}
    }
    PartDescriptor {
        id: body.id.clone(),
        label,
        role,
        z_min,
        z_max,
        thickness: body.thickness,
        pose: body.pose,
        process_configurable,
        preset_configurable,
        thickness_configurable,
        editable_fields,
    }
}
