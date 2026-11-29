//! Plate-to-case fastening for the two-piece mount architectures.
use super::two_piece::{PlateMount, build_two_piece};
use super::{ArchitectureCompiler, CompileContext, CompiledEnclosure};
use crate::mechanical::{
    joints::{JointKind, JointSpec},
    placement,
};
use crate::model::*;

pub(super) struct TopMountCompiler {
    pub(super) two_piece: TwoPieceSpec,
}

impl ArchitectureCompiler for TopMountCompiler {
    fn name(&self) -> &'static str {
        "top-mount"
    }

    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure {
        build_two_piece(ctx, &self.two_piece, PlateMount::Top)
    }
}

pub(super) struct BottomMountCompiler {
    pub(super) two_piece: TwoPieceSpec,
}

impl ArchitectureCompiler for BottomMountCompiler {
    fn name(&self) -> &'static str {
        "bottom-mount"
    }

    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure {
        build_two_piece(ctx, &self.two_piece, PlateMount::Bottom)
    }
}

pub(super) struct IntegratedPlateCompiler {
    pub(super) two_piece: TwoPieceSpec,
}

impl ArchitectureCompiler for IntegratedPlateCompiler {
    fn name(&self) -> &'static str {
        "integrated-plate"
    }

    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure {
        build_two_piece(ctx, &self.two_piece, PlateMount::Integrated)
    }
}

/// Use authored plate mount anchors when present, otherwise choose clear perimeter locations.
/// Closure anchors reserve their own footprint because they fasten the two shells together.
pub(super) fn emit_plate_mounts(
    ctx: &CompileContext<'_>,
    mode: PlateMount,
    closures: &[Mount],
    plate_material: &[Contour],
    top_z: f64,
    out: &mut CompiledEnclosure,
) -> Vec<Mount> {
    let d = ctx.datums;
    let (kind, direction, z_from, z_to, receiver) = match mode {
        PlateMount::Top => (
            JointKind::TopMountScrew,
            1.0,
            d.plate_top,
            top_z,
            "top-case",
        ),
        PlateMount::Bottom => (
            JointKind::BottomMountScrew,
            -1.0,
            d.plate_bottom,
            d.floor_z,
            "bottom",
        ),
        PlateMount::Separate | PlateMount::Integrated => return Vec::new(),
    };
    if (z_to - z_from).abs() <= 0.0 {
        // Only Top/Bottom reach here; Separate/Integrated returned above.
        let message = if mode == PlateMount::Top {
            format!(
                "Top Mount has a zero-depth receiver: the bezel top (+{top_z:.2} mm) must sit \
                 above the plate top (+{:.2} mm) to leave room for blind upper-shell \
                 receivers. Raise bezel_top_height above +{:.2} mm.",
                d.plate_top, d.plate_top
            )
        } else {
            format!(
                "Bottom Mount has a zero-depth receiver: the case floor (+{:.2} mm) must sit \
                 below the plate underside (+{:.2} mm) to leave room for blind lower-shell \
                 receivers.",
                d.floor_z, d.plate_bottom
            )
        };
        super::push_issue(
            out,
            "plate-mount-receiver",
            Severity::Error,
            &message,
            vec![receiver.into(), "plate".into()],
        );
        return Vec::new();
    }
    let config = ctx.config;
    let mounts = if config.mounts.is_empty() {
        let mut material = plate_material.to_vec();
        for closure in closures {
            let radius = closure.boss_diameter.unwrap_or(closure.hole_diameter) / 2.0;
            let pad = crate::geometry2d::regular_polygon(closure.at, radius, radius, 16, true);
            material = crate::geometry2d::subtract_polygon(&material, &pad);
        }
        let search = placement::MountSearch {
            material: &material,
            pcb: None,
            keepouts: ctx.keepouts,
            clearance: config.clearance,
            rim_margin: config.clearance,
            upper_clearance: None,
        };
        let hole = 2.2;
        search.mounts_in_z_range(
            hole,
            hole / 2.0 + placement::radial_wall(config),
            placement::target_count(ctx.contours),
            "plate-mount-",
            (z_to.min(d.plate_bottom), z_to.max(z_from)),
        )
    } else {
        config.mounts.clone()
    };
    for mount in &mounts {
        let boss_diameter = (mode == PlateMount::Bottom).then(|| {
            mount
                .boss_diameter
                .unwrap_or(mount.hole_diameter + 2.0 * placement::radial_wall(config))
        });
        let pcb_keepout_diameter = boss_diameter.map(|d| d + 2.0 * config.clearance);
        // Bottom-mount bosses rise from the case floor through the PCB plane up to the plate,
        // so any anchor intersecting the PCB requires a boss-clearance PCB hole (B3).
        let needs_pcb_hole = mode == PlateMount::Bottom
            && crate::mechanical::clearance::overlaps_pcb(
                mount.at,
                pcb_keepout_diameter.unwrap_or(mount.hole_diameter),
                ctx.contours,
            );
        out.joints.push(JointSpec {
            id: mount.id.clone(),
            kind,
            at: mount.at,
            axis: Vec3 {
                x: 0.0,
                y: 0.0,
                z: direction,
            },
            z_from,
            z_to,
            hole_diameter: mount.hole_diameter,
            boss_diameter,
            receiver_body_id: receiver.into(),
            pass_through_body_ids: vec!["plate".into()],
            needs_pcb_hole,
            pcb_keepout_diameter,
            hardware: None,
        });
    }
    mounts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanical::compilers::two_piece::tests::{body, compile, document, fastener, spec};
    use crate::mechanical::resolve;
    use crate::test_support::{definition, part_at, rectangle};

    #[test]
    fn separated_plates_fastened_to_opposite_shells_use_opposite_screw_axes() {
        let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let two_piece = spec();
        for (architecture, kind, axis, from, to, receiver) in [
            (
                EnclosureArchitecture::TopMount {
                    two_piece: two_piece.clone(),
                },
                JointKind::TopMountScrew,
                1.0,
                5.0,
                8.0,
                "top-case",
            ),
            (
                EnclosureArchitecture::BottomMount {
                    two_piece: two_piece.clone(),
                },
                JointKind::BottomMountScrew,
                -1.0,
                3.5,
                -2.1,
                "bottom",
            ),
        ] {
            let mut doc = document(architecture);
            doc.mechanical.as_mut().unwrap().mounts = vec![fastener("plate-screw", 2.5, 20.0)];
            let compiled = if axis > 0.0 {
                compile(
                    &doc,
                    &pcb,
                    TopMountCompiler {
                        two_piece: two_piece.clone(),
                    },
                )
            } else {
                compile(
                    &doc,
                    &pcb,
                    BottomMountCompiler {
                        two_piece: two_piece.clone(),
                    },
                )
            };
            let joint = compiled
                .joints
                .iter()
                .find(|joint| joint.id == "plate-screw")
                .unwrap();
            assert_eq!(joint.kind, kind);
            assert_eq!(
                joint.axis,
                Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: axis
                }
            );
            assert_eq!((joint.z_from, joint.z_to), (from, to));
            assert_eq!(joint.receiver_body_id, receiver);
            assert_eq!(joint.pass_through_body_ids, ["plate"]);
            // BottomMount bosses cross the PCB at (2.5, 20) inside the 60x40 board,
            // so they MUST emit a boss-clearance PCB hole requirement (B3).
            let expects_pcb_hole = kind == JointKind::BottomMountScrew;
            assert_eq!(joint.needs_pcb_hole, expects_pcb_hole);
            let closure = compiled
                .joints
                .iter()
                .find(|joint| joint.kind == JointKind::ClosureScrew)
                .unwrap();
            assert_eq!(closure.receiver_body_id, "top-case");
            assert_eq!(closure.pass_through_body_ids, ["bottom"]);
            assert_eq!(closure.z_to, 8.0);

            let assembly = resolve(&doc, &pcb);
            assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
            assert!(crate::case::prepare(&assembly.case).is_ok());
            let plate = body(&assembly, "plate");
            assert_eq!(plate.body.role, Some(BodyRole::Plate));
            assert_eq!(plate.body.z, Some(3.5));
            assert_eq!(plate.body.thickness, 1.5);
            assert!(
                plate
                    .body
                    .mounts
                    .iter()
                    .flatten()
                    .any(|mount| mount.id == "plate-screw")
            );
            assert!(body(&assembly, receiver).body.features.iter().flatten().any(|feature| {
                matches!(feature, CaseFeature::RoundSeat { id, .. } if id == "seat:plate-screw")
            }));
            assert_eq!(
                assembly
                    .pcb_mount_requirements
                    .iter()
                    .any(|req| req.id == "plate-screw"),
                expects_pcb_hole
            );
        }
    }

    #[test]
    fn top_mount_rejects_zero_depth_receivers() {
        let mut two_piece = spec();
        two_piece.bezel_top_height = 5.0;
        let doc = document(EnclosureArchitecture::TopMount {
            two_piece: two_piece.clone(),
        });
        let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let compiled = compile(
            &doc,
            &pcb,
            TopMountCompiler {
                two_piece: two_piece.clone(),
            },
        );
        assert!(compiled.generation_blocked);
        assert!(
            !compiled
                .joints
                .iter()
                .any(|joint| joint.kind == JointKind::TopMountScrew),
            "no plate joints without receiver depth"
        );
        let assembly = resolve(&doc, &pcb);
        assert!(assembly.generation_blocked);
        let finding = assembly
            .diagnostics
            .iter()
            .find(|finding| finding.id == "mechanical:plate-mount-receiver")
            .unwrap();
        assert_eq!(finding.severity, Severity::Error);
        assert!(
            finding.message.contains("zero-depth"),
            "{}",
            finding.message
        );
        assert!(
            finding.message.contains("bezel_top_height"),
            "{}",
            finding.message
        );
    }

    #[test]
    fn integrated_plate_keeps_switch_holes_and_raised_bezel_in_the_same_body() {
        let mut doc = document(EnclosureArchitecture::IntegratedPlate { two_piece: spec() });
        doc.boards[0].part_ids.push("sw1".into());
        doc.parts.push(part_at("sw1", "switch", 25.0, 20.0));
        doc.definitions.push(definition("switch", "switch", None));
        doc.mechanical.as_mut().unwrap().profiles.push(
            crate::mechanical::builtin_profile(
                "switch".into(),
                MechanicalBuiltinProfile::MxSwitch,
                3.5,
            )
            .unwrap(),
        );
        let assembly = resolve(&doc, &[rectangle(0.0, 0.0, 60.0, 40.0)]);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        assert!(crate::case::prepare(&assembly.case).is_ok());
        assert!(
            assembly
                .case
                .bodies
                .iter()
                .all(|body| body.body.id != "plate")
        );
        assert!(assembly.stack.iter().all(|layer| layer.id != "plate"));
        let top = body(&assembly, "top-case");
        assert_eq!(top.body.role, Some(BodyRole::TopCase));
        assert!(top.body.ops.iter().any(|op| matches!(op, BodyOp::Extrude { holes, z_min, z_max, .. } if holes.len() == 1 && (*z_min, *z_max) == (3.5, 5.0))));
        assert!(top.body.ops.iter().any(|op| matches!(op, BodyOp::Extrude { holes, z_min, z_max, .. } if holes.len() == 1 && (*z_min, *z_max) == (5.0, 8.0))));
        for id in ["bottom", "top-case"] {
            assert!(body(&assembly, id).body.ops.iter().any(
                |op| matches!(op, BodyOp::SubtractCylinder { id, .. } if id == "hole:case-screw")
            ));
        }
    }
}
