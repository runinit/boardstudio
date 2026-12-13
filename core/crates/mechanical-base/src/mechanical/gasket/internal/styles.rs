//! Closure-style feature builders: screw-land and magnetic-closure features.
use super::super::shared::*;
use super::constants::*;
use super::envelope::closure_land;
use super::state::InternalGasket;
use crate::geometry2d::{add, scale};
use crate::mechanical::shell_builder::ShellBuilder;
use crate::model::*;

pub(super) struct MagnetPocketBands {
    pub(super) radius: f64,
    pub(super) lower: (f64, f64),
    pub(super) upper: (f64, f64),
}

impl InternalGasket<'_> {
    pub(super) fn build_closure_features(
        &self,
        bottom_features: &mut Vec<BodyOp>,
        top_features: &mut Vec<BodyOp>,
        openings: &mut Vec<CaseOpening>,
        result: &mut MechanicalAssembly,
    ) {
        let env = self.env;
        let hardware = &self.settings.hardware;
        for (id, c) in &self.closures {
            let at = add(c.at, scale(c.normal, env.front + env.closure_radius));
            let land_idx = bottom_features.len();
            ShellBuilder::push_support_prism(
                bottom_features,
                format!("land:{id}:{land_idx}"),
                closure_land(c, env, 0., self.settings.tolerance),
                env.floor_z,
                env.parting - env.floor_z,
                None,
            );
            let bore_idx = bottom_features.len();
            ShellBuilder::push_round_seat(
                bottom_features,
                format!("bore:{id}:{bore_idx}"),
                at,
                env.bottom_z,
                env.parting - env.bottom_z,
                hardware.hole_diameter,
                None,
            );
            let head_semantic = match hardware.head_profile {
                ScrewHeadProfile::Flat => FeatureSemantic::Counterbore,
                ScrewHeadProfile::Countersunk => FeatureSemantic::Countersink,
            };
            let head_id = format!("head:{id}:{}", bottom_features.len());
            match hardware.head_profile {
                ScrewHeadProfile::Flat => ShellBuilder::push_round_seat(
                    bottom_features,
                    head_id,
                    at,
                    env.bottom_z,
                    hardware.head_height,
                    hardware.head_diameter,
                    Some(head_semantic),
                ),
                ScrewHeadProfile::Countersunk => ShellBuilder::push_conical_seat(
                    bottom_features,
                    head_id,
                    at,
                    env.bottom_z,
                    hardware.head_height,
                    hardware.head_diameter,
                    hardware.hole_diameter,
                    Some(head_semantic),
                ),
            }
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
            let seat_idx = top_features.len();
            ShellBuilder::push_round_seat(
                top_features,
                format!("{seat}:{id}:{seat_idx}"),
                at,
                env.parting - env.boss_depth,
                hardware.seat_depth,
                diameter,
                Some(seat_semantic),
            );
            let lead_idx = top_features.len();
            ShellBuilder::push_conical_seat(
                top_features,
                format!("{seat}-lead:{id}:{lead_idx}"),
                at,
                env.parting - env.boss_depth,
                hardware.seat_lead_depth,
                lead,
                diameter,
                Some(lead_semantic),
            );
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

    pub(super) fn magnet_pocket_bands(&self) -> Option<MagnetPocketBands> {
        let (pocket_diameter, pocket_depth, _) = self.magnet_pocket()?;
        let radius = pocket_diameter / 2.0;
        let lower = (self.env.parting - pocket_depth, self.env.parting);
        let upper = (self.env.parting, self.env.parting + pocket_depth);
        Some(MagnetPocketBands {
            radius,
            lower,
            upper,
        })
    }

    pub(super) fn bar_end_caps_rounded(&self) -> (bool, bool) {
        let rounded = |part_id: &str| match self.closure {
            CaseClosureSpec::MagneticRails {
                profile: MagneticRailProfile::Bar { end_cap },
                ..
            } => match end_cap {
                MagneticRailEndCap::Rounded => true,
                MagneticRailEndCap::Square => false,
                MagneticRailEndCap::Auto => *part_method(self.config, part_id) == PlateMethod::Cnc,
            },
            _ => false,
        };
        (rounded("bottom"), rounded("top-case"))
    }

    /// Opposed blind magnet pockets in the outboard closure rails: one pocket
    /// opening downward into each lower rail block and one opening upward into
    /// each upper rail, so closure force never touches the floating assembly.
    pub(super) fn build_magnet_features(
        &self,
        bottom_features: &mut Vec<BodyOp>,
        top_features: &mut Vec<BodyOp>,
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
            let land_idx = bottom_features.len();
            ShellBuilder::push_support_prism(
                bottom_features,
                format!("magnet-land:{id}:{land_idx}"),
                self.closure_land_poly(c, 0., self.settings.tolerance),
                env.floor_z,
                env.parting - env.floor_z,
                None,
            );
            let lower_idx = bottom_features.len();
            ShellBuilder::push_round_seat(
                bottom_features,
                format!("magnet-pocket-lower:{id}:{lower_idx}"),
                at,
                env.parting - pocket_depth,
                pocket_depth,
                pocket_diameter,
                Some(FeatureSemantic::MagnetPocket),
            );
            let upper_idx = top_features.len();
            ShellBuilder::push_round_seat(
                top_features,
                format!("magnet-pocket-upper:{id}:{upper_idx}"),
                at,
                env.parting,
                pocket_depth,
                pocket_diameter,
                Some(FeatureSemantic::MagnetPocket),
            );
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
