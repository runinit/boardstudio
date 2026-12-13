//! Closure-style feature builders: screw-land and magnetic-closure features.
use super::super::shared::*;
use super::constants::*;
use super::envelope::{InternalEnvelope, closure_land};
use super::state::InternalGasket;
use crate::compilers::shared::CompiledEnclosure;
use crate::geometry2d::{add, scale};
use crate::mechanical::joints::{JointKind, JointSpec};
use crate::mechanical::shell_builder::ShellBuilder;
use crate::model::*;

fn push_land(
    features: &mut Vec<BodyOp>,
    prefix: &str,
    id: &str,
    poly: Vec<Vec2>,
    env: &InternalEnvelope,
) {
    let idx = features.len();
    ShellBuilder::push_support_prism(
        features,
        format!("{prefix}:{id}:{idx}"),
        poly,
        env.floor_z,
        env.parting - env.floor_z,
        None,
    );
}

impl InternalGasket<'_> {
    pub(super) fn build_closure_features(
        &self,
        bottom_features: &mut Vec<BodyOp>,
        top_features: &mut Vec<BodyOp>,
        openings: &mut Vec<CaseOpening>,
        out: &mut CompiledEnclosure,
    ) {
        let env = self.env;
        let hardware = &self.settings.hardware;
        let joint_hardware =
            closure_hardware_spec(hardware, env.length, env.parting - env.boss_depth);
        let axis = Vec3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        };
        for (id, c) in &self.closures {
            let at = add(c.at, scale(c.normal, env.front + env.closure_radius));
            let land = closure_land(c, env, 0., self.settings.tolerance);
            push_land(bottom_features, "land", id, land, env);
            if env.boss_depth > 0. {
                let boss_front = env.front + env.closure_radius - env.boss_radius;
                let boss_outer = env.front + env.closure_radius + env.boss_radius;
                let boss_idx = top_features.len();
                ShellBuilder::push_support_prism(
                    top_features,
                    format!("closure-boss:{id}:{boss_idx}"),
                    rectangle(c, 2. * env.boss_radius, -boss_front, boss_outer),
                    env.parting - env.boss_depth,
                    env.boss_depth + env.top_height / 2.,
                    None,
                );
                openings.push(CaseOpening {
                    points: rectangle(
                        c,
                        2. * (env.boss_radius + env.clearance),
                        -(boss_front - env.clearance),
                        boss_outer + env.clearance,
                    ),
                    z: env.parting - env.boss_depth - env.clearance,
                    height: env.boss_depth + env.clearance,
                });
            }
            let (needs_pcb_hole, pcb_keepout_diameter) =
                saved_closure_pcb_requirement(self.config, id, self.accepted_contours);
            out.joints.push(JointSpec {
                id: id.clone(),
                kind: JointKind::ClosureScrew,
                at,
                axis,
                z_from: env.bottom_z,
                z_to: env.parting,
                hole_diameter: hardware.hole_diameter,
                boss_diameter: None,
                receiver_body_id: "top-case".into(),
                pass_through_body_ids: vec!["bottom".into()],
                needs_pcb_hole,
                pcb_keepout_diameter,
                hardware: Some(joint_hardware.clone()),
            });
        }
    }

    /// Opposed blind magnet pockets in the outboard closure rails: one pocket
    /// opening downward into each lower rail block and one opening upward into
    /// each upper rail, so closure force never touches the floating assembly.
    pub(super) fn build_magnet_features(
        &self,
        bottom_features: &mut Vec<BodyOp>,
        top_features: &mut Vec<BodyOp>,
        out: &mut CompiledEnclosure,
    ) -> Result<(), String> {
        let env = self.env;
        let Some((pocket_diameter, pocket_depth, _)) = self.magnet_pocket() else {
            return Err("Magnetic closure needs magnet dimensions.".into());
        };
        if env.parting + pocket_depth > env.parting + env.top_height - MAGNET_MIN_WALL_MM + 1e-9 {
            return Err(format!(
                "Magnet pockets (Ø{pocket_diameter:.2} × {pocket_depth:.2} mm) need at least {MAGNET_MIN_WALL_MM:.1} mm of blind roof below the {top:.2} mm bezel; raise the bezel or shorten the pockets.",
                top = env.parting + env.top_height,
            ));
        }
        if env.parting - pocket_depth < env.floor_z + MAGNET_MIN_WALL_MM - 1e-9 {
            return Err(format!(
                "Magnet pockets leave less than {MAGNET_MIN_WALL_MM:.1} mm above the case floor; deepen the floor or shorten the pockets."
            ));
        }
        for (id, c) in &self.closures {
            let at = self.magnet_center(c);
            let land = self.closure_land_poly(c, 0., self.settings.tolerance);
            push_land(bottom_features, "magnet-land", id, land, env);
            for (features, prefix, z) in [
                (
                    &mut *bottom_features,
                    "magnet-pocket-lower",
                    env.parting - pocket_depth,
                ),
                (&mut *top_features, "magnet-pocket-upper", env.parting),
            ] {
                let idx = features.len();
                ShellBuilder::push_round_seat(
                    features,
                    format!("{prefix}:{id}:{idx}"),
                    at,
                    z,
                    pocket_depth,
                    pocket_diameter,
                    Some(FeatureSemantic::MagnetPocket),
                );
            }
            out.generated_materials.push(MechanicalMaterialSpecification {
                adhesive_thickness: 0.,
                id: format!("magnet:{id}"),
                feature_id: id.clone(),
                quantity: 2,
                size: Vec3 {
                    x: pocket_diameter - MAGNET_POCKET_ALLOWANCE_MM,
                    y: pocket_diameter - MAGNET_POCKET_ALLOWANCE_MM,
                    z: pocket_depth - MAGNET_POCKET_ALLOWANCE_MM / 2.,
                },
                preset_id: None,
                material: Some("Sintered NdFeB magnet".into()),
                notes: "Opposed blind closure-magnet pair; glue into the rail pockets with alternating polarity.".into(),
            });
        }
        Ok(())
    }
}
