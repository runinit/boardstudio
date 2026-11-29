//! Unified typed fastener/joint specification and compiler.
use crate::model::*;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum JointKind {
    ClosureScrew,
    TrayStandoff,
    RigidSupport,
    #[allow(dead_code)]
    TopMountScrew,
    #[allow(dead_code)]
    BottomMountScrew,
    #[allow(dead_code)]
    SandwichThroughBolt,
    #[allow(dead_code)]
    WeightFastener,
    #[allow(dead_code)]
    DaughterboardMount,
    #[allow(dead_code)]
    SidePanelFastener,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct JointSpec {
    pub(super) id: String,
    pub(super) kind: JointKind,
    pub(super) at: Vec2,
    pub(super) axis: Vec3,
    pub(super) z_from: f64,
    pub(super) z_to: f64,
    pub(super) hole_diameter: f64,
    pub(super) boss_diameter: Option<f64>,
    pub(super) receiver_body_id: String,
    pub(super) pass_through_body_ids: Vec<String>,
    pub(super) needs_pcb_hole: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct CompiledJoints {
    pub(super) mounts_by_body: BTreeMap<String, Vec<Mount>>,
    pub(super) features_by_body: BTreeMap<String, Vec<CaseFeature>>,
    pub(super) semantics_by_body: BTreeMap<String, BTreeMap<String, FeatureSemantic>>,
    pub(super) pcb_requirements: Vec<PcbMountRequirement>,
    pub(super) hardware: Vec<MechanicalHardwareSpecification>,
}

fn body_accepts_boss(body: Option<&CaseIR>, config: &MechanicalConfiguration) -> bool {
    let Some(body) = body else {
        return false;
    };
    let role = body.body.effective_role();
    if role == BodyRole::BottomCase && super::rules::uses_sheet_bottom(config) {
        return false;
    }
    if matches!(
        role,
        BodyRole::MidLayer | BodyRole::Foam | BodyRole::Spacer | BodyRole::GasketElement
    ) {
        return false;
    }
    if role == BodyRole::Plate && body.body.kind == CaseKind::Plate {
        return false;
    }
    true
}

fn seat_semantic_for_body(
    config: &MechanicalConfiguration,
    body_id: &str,
) -> Option<FeatureSemantic> {
    let method = super::rules::body_process_method(config, body_id);
    let profile = super::dfm::process_profile(config, body_id);
    match method {
        PlateMethod::Cnc => Some(FeatureSemantic::TappedHole),
        PlateMethod::Printed if profile == Some(ManufacturingProcessProfile::Jlc3dpSla) => {
            Some(FeatureSemantic::TappedHole)
        }
        PlateMethod::Printed => Some(FeatureSemantic::HeatSetInsert),
        PlateMethod::CutSheet | PlateMethod::PcbFr4 => None,
    }
}

fn emits_seat_features(kind: JointKind) -> bool {
    matches!(
        kind,
        JointKind::TopMountScrew
            | JointKind::BottomMountScrew
            | JointKind::SandwichThroughBolt
            | JointKind::WeightFastener
            | JointKind::DaughterboardMount
            | JointKind::SidePanelFastener
    )
}

fn emits_counterbore(kind: JointKind) -> bool {
    matches!(
        kind,
        JointKind::TopMountScrew
            | JointKind::BottomMountScrew
            | JointKind::SandwichThroughBolt
            | JointKind::WeightFastener
            | JointKind::SidePanelFastener
    )
}

fn hole_mount(joint: &JointSpec) -> Mount {
    Mount {
        id: joint.id.clone(),
        at: joint.at,
        kind: MountKind::Hole,
        hole_diameter: joint.hole_diameter,
        boss_diameter: None,
        height: None,
    }
}

fn pcb_drill_diameter(joint: &JointSpec, clearance: f64) -> f64 {
    match joint.kind {
        // Tray standoffs seat against the PCB underside; only the fastener passes through.
        JointKind::TrayStandoff => joint.hole_diameter,
        JointKind::RigidSupport | JointKind::ClosureScrew | JointKind::SandwichThroughBolt => joint
            .boss_diameter
            .map_or(joint.hole_diameter, |boss| boss + 2.0 * clearance),
        _ => joint.hole_diameter,
    }
}

/// Compiles typed [`JointSpec`] relationships into per-body mounts, features,
/// feature semantics, and derived PCB mounting-hole requirements.
pub(super) fn compile_joints(
    joints: &[JointSpec],
    bodies: &[CaseIR],
    config: &MechanicalConfiguration,
) -> CompiledJoints {
    let mut compiled = CompiledJoints::default();
    let bodies_by_id: BTreeMap<&str, &CaseIR> = bodies
        .iter()
        .map(|body| (body.body.id.as_str(), body))
        .collect();

    for joint in joints {
        let receiver = bodies_by_id.get(joint.receiver_body_id.as_str()).copied();
        let span = (joint.z_to - joint.z_from).abs();
        let receiver_accepts_boss = body_accepts_boss(receiver, config);

        let receiver_mount = if receiver_accepts_boss && joint.boss_diameter.is_some() && span > 0.0
        {
            Mount {
                id: joint.id.clone(),
                at: joint.at,
                kind: MountKind::Boss,
                hole_diameter: joint.hole_diameter,
                boss_diameter: joint.boss_diameter,
                height: Some(span),
            }
        } else {
            hole_mount(joint)
        };
        compiled
            .mounts_by_body
            .entry(joint.receiver_body_id.clone())
            .or_default()
            .push(receiver_mount);

        for pass_id in &joint.pass_through_body_ids {
            compiled
                .mounts_by_body
                .entry(pass_id.clone())
                .or_default()
                .push(hole_mount(joint));
        }

        if emits_seat_features(joint.kind) {
            if receiver_accepts_boss
                && span > 0.0
                && let Some(semantic) = seat_semantic_for_body(config, &joint.receiver_body_id)
            {
                let seat_id = format!("seat:{}", joint.id);
                compiled
                    .features_by_body
                    .entry(joint.receiver_body_id.clone())
                    .or_default()
                    .push(CaseFeature::RoundSeat {
                        id: seat_id.clone(),
                        at: joint.at,
                        z: joint.z_from.min(joint.z_to),
                        height: span,
                        diameter: joint.hole_diameter,
                    });
                compiled
                    .semantics_by_body
                    .entry(joint.receiver_body_id.clone())
                    .or_default()
                    .insert(seat_id, semantic);
            }
            if emits_counterbore(joint.kind)
                && let Some(entry_id) = joint.pass_through_body_ids.first()
                && let Some(entry_body) = bodies_by_id.get(entry_id.as_str()).copied()
                && entry_body.body.thickness >= 2.0
            {
                let cb_id = format!("counterbore:{}", joint.id);
                let cb_height = (entry_body.body.thickness * 0.4).min(1.5);
                let cb_z = entry_body.body.z.unwrap_or(0.0);
                compiled
                    .features_by_body
                    .entry(entry_id.clone())
                    .or_default()
                    .push(CaseFeature::RoundSeat {
                        id: cb_id.clone(),
                        at: joint.at,
                        z: cb_z,
                        height: cb_height,
                        diameter: joint.hole_diameter * 1.8,
                    });
                compiled
                    .semantics_by_body
                    .entry(entry_id.clone())
                    .or_default()
                    .insert(cb_id, FeatureSemantic::Counterbore);
            }
        }

        if joint.needs_pcb_hole {
            let keepout_diameter =
                joint.boss_diameter.unwrap_or(joint.hole_diameter) + 2.0 * config.clearance;
            let drill_diameter = pcb_drill_diameter(joint, config.clearance);
            compiled.pcb_requirements.push(PcbMountRequirement {
                id: joint.id.clone(),
                at: joint.at,
                drill_diameter,
                keepout_diameter,
            });
        }
    }

    compiled
}

/// Applies compiled mounts, features, and semantic tags onto resolved case bodies.
pub(super) fn apply_compiled_joints(bodies: &mut [CaseIR], compiled: &CompiledJoints) {
    for body in bodies {
        let id = &body.body.id;
        if let Some(mounts) = compiled.mounts_by_body.get(id) {
            body.body
                .mounts
                .get_or_insert_with(Vec::new)
                .extend(mounts.iter().cloned());
        }
        if let Some(features) = compiled.features_by_body.get(id) {
            body.body
                .features
                .get_or_insert_with(Vec::new)
                .extend(features.iter().cloned());
        }
        if let Some(semantics) = compiled.semantics_by_body.get(id) {
            body.body
                .feature_semantics
                .extend(semantics.iter().map(|(key, value)| (key.clone(), *value)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanical::plate_case_ir;
    use crate::test_support::*;

    fn body_with_role(id: &str, role: BodyRole, kind: CaseKind, z: f64, thickness: f64) -> CaseIR {
        let mut ir = plate_case_ir(
            0,
            id,
            id,
            "board",
            Some(z),
            thickness,
            vec![rectangle(0.0, 0.0, 60.0, 40.0)],
        );
        ir.body.role = Some(role);
        ir.body.kind = kind.clone();
        ir.body.mounts = Some(Vec::new());
        if kind != CaseKind::Plate {
            ir.body.wall_height = Some(6.0);
            ir.body.wall_thickness = Some(2.0);
        }
        ir
    }

    fn base_joint(kind: JointKind, id: &str, receiver: &str, pass_through: Vec<&str>) -> JointSpec {
        JointSpec {
            id: id.into(),
            kind,
            at: Vec2 { x: 20.0, y: 20.0 },
            axis: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
            z_from: -4.0,
            z_to: 0.0,
            hole_diameter: 2.2,
            boss_diameter: Some(6.0),
            receiver_body_id: receiver.into(),
            pass_through_body_ids: pass_through.into_iter().map(String::from).collect(),
            needs_pcb_hole: true,
        }
    }

    #[test]
    fn closure_screw_creates_boss_on_walled_bottom_hole_on_plate_and_pcb_requirement() {
        let cfg = config();
        let mut bodies = vec![
            body_with_role("plate", BodyRole::Plate, CaseKind::Plate, 3.5, 1.5),
            body_with_role("bottom", BodyRole::BottomCase, CaseKind::Tray, -6.0, 2.0),
        ];
        let joints = vec![base_joint(
            JointKind::ClosureScrew,
            "closure-1",
            "bottom",
            vec!["plate"],
        )];

        let compiled = compile_joints(&joints, &bodies, &cfg);
        apply_compiled_joints(&mut bodies, &compiled);

        let bottom_mount = &bodies[1].body.mounts.as_ref().unwrap()[0];
        assert_eq!(bottom_mount.kind, MountKind::Boss);
        assert_eq!(bottom_mount.boss_diameter, Some(6.0));
        assert_eq!(bottom_mount.height, Some(4.0));

        let plate_mount = &bodies[0].body.mounts.as_ref().unwrap()[0];
        assert_eq!(plate_mount.kind, MountKind::Hole);
        assert_eq!(plate_mount.boss_diameter, None);
        assert_eq!(plate_mount.height, None);

        assert_eq!(compiled.pcb_requirements.len(), 1);
        assert!((compiled.pcb_requirements[0].drill_diameter - 6.4).abs() < 1e-9);
        assert!((compiled.pcb_requirements[0].keepout_diameter - 6.4).abs() < 1e-9);
    }

    #[test]
    fn tray_standoff_and_rigid_support_derive_distinct_pcb_drill_diameters() {
        let mut tray_cfg = config();
        tray_cfg.mount = MechanicalMount::Tray;
        let bodies = vec![
            body_with_role("plate", BodyRole::Plate, CaseKind::Plate, 3.5, 1.5),
            body_with_role("bottom", BodyRole::BottomCase, CaseKind::Tray, -6.0, 2.0),
        ];

        let tray_compiled = compile_joints(
            &[base_joint(
                JointKind::TrayStandoff,
                "standoff-1",
                "bottom",
                vec![],
            )],
            &bodies,
            &tray_cfg,
        );
        assert_eq!(
            tray_compiled.mounts_by_body["bottom"][0].kind,
            MountKind::Boss
        );
        assert!(!tray_compiled.mounts_by_body.contains_key("plate"));
        assert!((tray_compiled.pcb_requirements[0].drill_diameter - 2.2).abs() < 1e-9);
        assert!((tray_compiled.pcb_requirements[0].keepout_diameter - 6.4).abs() < 1e-9);

        let rigid_cfg = config();
        let rigid_compiled = compile_joints(
            &[base_joint(
                JointKind::RigidSupport,
                "rigid-1",
                "bottom",
                vec!["plate"],
            )],
            &bodies,
            &rigid_cfg,
        );
        assert_eq!(
            rigid_compiled.mounts_by_body["bottom"][0].kind,
            MountKind::Boss
        );
        assert_eq!(
            rigid_compiled.mounts_by_body["plate"][0].kind,
            MountKind::Hole
        );
        assert!((rigid_compiled.pcb_requirements[0].drill_diameter - 6.4).abs() < 1e-9);
    }

    #[test]
    fn top_mount_screw_emits_insert_or_tap_and_counterbore_semantics() {
        let mut cfg = config();
        cfg.method = PlateMethod::Printed;
        let mut bodies = vec![
            body_with_role("plate", BodyRole::Plate, CaseKind::Plate, 3.5, 2.5),
            body_with_role("top-case", BodyRole::TopCase, CaseKind::Lid, 5.0, 3.0),
        ];
        let mut joint = base_joint(JointKind::TopMountScrew, "top-1", "top-case", vec!["plate"]);
        joint.needs_pcb_hole = false;
        joint.z_from = 5.0;
        joint.z_to = 8.0;

        let compiled = compile_joints(std::slice::from_ref(&joint), &bodies, &cfg);
        apply_compiled_joints(&mut bodies, &compiled);

        assert_eq!(
            bodies[1].body.feature_semantics.get("seat:top-1"),
            Some(&FeatureSemantic::HeatSetInsert)
        );
        assert_eq!(
            bodies[0].body.feature_semantics.get("counterbore:top-1"),
            Some(&FeatureSemantic::Counterbore)
        );
        assert!(compiled.pcb_requirements.is_empty());

        cfg.method = PlateMethod::Cnc;
        let cnc_compiled = compile_joints(&[joint], &bodies, &cfg);
        assert_eq!(
            cnc_compiled.semantics_by_body["top-case"].get("seat:top-1"),
            Some(&FeatureSemantic::TappedHole)
        );
    }

    #[test]
    fn sandwich_through_bolt_and_sheet_bottom_downgrade_bosses_to_holes() {
        let mut cfg = config();
        cfg.bottom_style = Some(MechanicalBottomStyle::Sheet);
        let mut bodies = vec![
            body_with_role("plate", BodyRole::Plate, CaseKind::Plate, 3.5, 2.0),
            body_with_role(
                "middle-frame",
                BodyRole::MidLayer,
                CaseKind::Plate,
                -2.0,
                5.5,
            ),
            body_with_role("bottom", BodyRole::BottomCase, CaseKind::Plate, -4.0, 2.0),
        ];
        let bolt = base_joint(
            JointKind::SandwichThroughBolt,
            "bolt-1",
            "bottom",
            vec!["plate", "middle-frame"],
        );
        let compiled = compile_joints(&[bolt], &bodies, &cfg);
        apply_compiled_joints(&mut bodies, &compiled);

        for body in &bodies {
            let mount = &body.body.mounts.as_ref().unwrap()[0];
            assert_eq!(mount.kind, MountKind::Hole, "{}", body.body.id);
            assert_eq!(mount.boss_diameter, None);
            assert_eq!(mount.height, None);
        }
        assert_eq!(
            bodies[0].body.feature_semantics.get("counterbore:bolt-1"),
            Some(&FeatureSemantic::Counterbore)
        );
        assert_eq!(compiled.pcb_requirements.len(), 1);
    }
}
