//! Closure-style feature builders: screw-land and magnetic-closure features.
use super::super::shared::*;
use super::constants::*;
use super::envelope::closure_land;
use super::state::InternalGasket;
use crate::geometry2d::{add, scale};
use crate::model::*;

impl InternalGasket<'_> {
    pub(super) fn build_closure_features(
        &self,
        bottom_features: &mut Vec<CaseFeature>,
        top_features: &mut Vec<CaseFeature>,
        bottom_semantics: &mut std::collections::BTreeMap<String, FeatureSemantic>,
        top_semantics: &mut std::collections::BTreeMap<String, FeatureSemantic>,
        openings: &mut Vec<CaseOpening>,
        result: &mut MechanicalAssembly,
    ) {
        let env = self.env;
        let hardware = &self.settings.hardware;
        for (id, c) in &self.closures {
            let at = add(c.at, scale(c.normal, env.front + env.closure_radius));
            bottom_features.push(CaseFeature::SupportPrism {
                id: format!("land:{id}"),
                points: closure_land(c, env, 0., self.settings.tolerance),
                z: env.floor_z,
                height: env.parting - env.floor_z,
            });
            bottom_features.push(CaseFeature::RoundSeat {
                id: format!("bore:{id}"),
                at,
                z: env.bottom_z,
                height: env.parting - env.bottom_z,
                diameter: hardware.hole_diameter,
            });
            let head_id = format!("head:{id}");
            bottom_semantics.insert(
                head_id.clone(),
                match hardware.head_profile {
                    ScrewHeadProfile::Flat => FeatureSemantic::Counterbore,
                    ScrewHeadProfile::Countersunk => FeatureSemantic::Countersink,
                },
            );
            bottom_features.push(match hardware.head_profile {
                ScrewHeadProfile::Flat => CaseFeature::RoundSeat {
                    id: head_id,
                    at,
                    z: env.bottom_z,
                    height: hardware.head_height,
                    diameter: hardware.head_diameter,
                },
                ScrewHeadProfile::Countersunk => CaseFeature::ConicalSeat {
                    id: head_id,
                    at,
                    z: env.bottom_z,
                    height: hardware.head_height,
                    diameter: hardware.head_diameter,
                    end_diameter: hardware.hole_diameter,
                },
            });
            if env.boss_depth > 0. {
                let boss_front = env.front + env.closure_radius - env.boss_radius;
                let boss_outer = env.front + env.closure_radius + env.boss_radius;
                top_features.push(CaseFeature::SupportPrism {
                    id: format!("closure-boss:{id}"),
                    points: rectangle(c, 2. * env.boss_radius, -boss_front, boss_outer),
                    z: env.parting - env.boss_depth,
                    height: env.boss_depth + env.top_height / 2.,
                });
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
            let tapped = hardware.installation == InsertInstallation::Tapped;
            let (seat, diameter, lead, seat_semantic, lead_semantic) = if tapped {
                (
                    "tap",
                    hardware.thread_diameter - hardware.pitch,
                    hardware.thread_diameter,
                    FeatureSemantic::TappedHole,
                    FeatureSemantic::TappedHole,
                )
            } else {
                (
                    "insert",
                    hardware.seat_diameter,
                    hardware.seat_lead_diameter,
                    FeatureSemantic::HeatSetInsert,
                    FeatureSemantic::HeatSetInsertLead,
                )
            };
            let seat_id = format!("{seat}:{id}");
            top_semantics.insert(seat_id.clone(), seat_semantic);
            top_features.push(CaseFeature::RoundSeat {
                id: seat_id,
                at,
                z: env.parting - env.boss_depth,
                height: hardware.seat_depth,
                diameter,
            });
            let lead_id = format!("{seat}-lead:{id}");
            top_semantics.insert(lead_id.clone(), lead_semantic);
            top_features.push(CaseFeature::ConicalSeat {
                id: lead_id,
                at,
                z: env.parting - env.boss_depth,
                height: hardware.seat_lead_depth,
                diameter: lead,
                end_diameter: diameter,
            });
            let insert = (!tapped).then_some((
                "insert",
                "top-case",
                "Custom insert",
                hardware.insert_length,
            ));
            for (prefix, part_id, designation, dimension) in
                std::iter::once(("screw", "bottom", "Custom screw", env.length)).chain(insert)
            {
                result
                    .generated_hardware
                    .push(MechanicalHardwareSpecification {
                        id: format!("{prefix}:{id}"),
                        part_id: part_id.into(),
                        feature_id: id.clone(),
                        designation: designation.into(),
                        thread: hardware.thread.clone(),
                        length: dimension,
                        quantity: 1,
                        notes: Some(format!(
                            "Custom geometry {}: process and fit require review",
                            hardware.id
                        )),
                        tolerance: None,
                    });
            }
        }
    }

    /// Opposed blind magnet pockets in the outboard closure rails: one pocket
    /// opening downward into each lower rail block and one opening upward into
    /// each upper rail, so closure force never touches the floating assembly.
    pub(super) fn build_magnet_features(
        &self,
        bottom_features: &mut Vec<CaseFeature>,
        top_features: &mut Vec<CaseFeature>,
        bottom_semantics: &mut std::collections::BTreeMap<String, FeatureSemantic>,
        top_semantics: &mut std::collections::BTreeMap<String, FeatureSemantic>,
        result: &mut MechanicalAssembly,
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
            bottom_features.push(CaseFeature::SupportPrism {
                id: format!("magnet-land:{id}"),
                points: self.closure_land_poly(c, 0., self.settings.tolerance),
                z: env.floor_z,
                height: env.parting - env.floor_z,
            });
            let lower_id = format!("magnet-pocket-lower:{id}");
            bottom_semantics.insert(lower_id.clone(), FeatureSemantic::MagnetPocket);
            bottom_features.push(CaseFeature::RoundSeat {
                id: lower_id,
                at,
                z: env.parting - pocket_depth,
                height: pocket_depth,
                diameter: pocket_diameter,
            });
            let upper_id = format!("magnet-pocket-upper:{id}");
            top_semantics.insert(upper_id.clone(), FeatureSemantic::MagnetPocket);
            top_features.push(CaseFeature::RoundSeat {
                id: upper_id,
                at,
                z: env.parting,
                height: pocket_depth,
                diameter: pocket_diameter,
            });
            result
                .generated_materials
                .push(MechanicalMaterialSpecification {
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
                    notes: "Opposed blind closure-magnet pair; glue into the rail pockets with alternating polarity."
                        .into(),
                });
        }
        Ok(())
    }
}
