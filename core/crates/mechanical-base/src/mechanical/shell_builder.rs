//! Unified parametric `ShellBuilder` emitting arc-preserving `BodyOp`s.
use crate::case::{fillet_profile_with_arcs, group_outer_and_holes, offset_polygon};
use crate::mechanical::tilt::ResolvedUnderside;
use crate::model::*;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug)]
pub struct LipStepSpec {
    pub seam_z: f64,
    pub height: f64,
    pub width: f64,
    pub radial_clearance: f64,
    pub vertical_clearance: f64,
}

pub struct ShellBuilder {
    revision: u64,
    body: CaseBody,
    contours: Vec<Contour>,
    ops: Vec<BodyOp>,
}

pub fn unique_op_id_in_ops(ops: &[BodyOp], base: &str) -> String {
    unique_op_id(ops, base)
}

fn unique_op_id(ops: &[BodyOp], base: &str) -> String {
    if !ops.iter().any(|op| op.id() == base) {
        return base.to_string();
    }
    let mut counter = 2;
    loop {
        let candidate = format!("{base}:{counter}");
        if !ops.iter().any(|op| op.id() == candidate) {
            return candidate;
        }
        counter += 1;
    }
}

impl ShellBuilder {
    #[allow(clippy::too_many_arguments)]
    pub fn flat_plate(
        revision: u64,
        id: impl Into<String>,
        name: impl Into<String>,
        board_id: impl Into<String>,
        role: BodyRole,
        z: f64,
        thickness: f64,
        contours: Vec<Contour>,
    ) -> Result<Self, String> {
        let id = id.into();
        let mut ops = Vec::new();
        // An empty outline still yields a metadata body (generation is
        // blocked upstream by `frame-outline`); only grouped contours emit ops.
        let grouped = if contours.is_empty() {
            Vec::new()
        } else {
            group_outer_and_holes(&contours, &id)?
        };
        for (i, (outer, holes)) in grouped.into_iter().enumerate() {
            ops.push(BodyOp::Extrude {
                id: format!("plate:{i}"),
                outer: ExactRing::from_polygon(&outer),
                holes: holes.iter().map(|h| ExactRing::from_polygon(h)).collect(),
                z_min: z,
                z_max: z + thickness,
                semantic: None,
            });
        }
        let body = CaseBody {
            id: id.clone(),
            name: name.into(),
            board_id: board_id.into(),
            role,
            explosion_group: None,
            pose: Pose3::IDENTITY,
            ops: Vec::new(),
            allow_multi_shell: contours.iter().filter(|c| !c.hole).count() > 1,
            thickness,
            material_id: None,
            z: Some(z),
            wall_height: None,
            wall_thickness: None,
            pcb_source: None,
        };
        Ok(Self {
            revision,
            body,
            contours,
            ops,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn walled_tub(
        revision: u64,
        id: impl Into<String>,
        name: impl Into<String>,
        board_id: impl Into<String>,
        z_bottom: f64,
        floor_z: f64,
        wall_top: f64,
        wall_thickness: f64,
        cavity_corner_radius: Option<f64>,
        underside: Option<ResolvedUnderside>,
        outer_contours: Vec<Contour>,
    ) -> Result<Self, String> {
        let id = id.into();
        let stock_z_min = underside.map(|u| u.stock_z_min).unwrap_or(z_bottom);
        let (body_z, body_thickness) = match underside {
            Some(u) => (Some(u.z_deepest), floor_z - u.z_deepest),
            None => (Some(z_bottom), (floor_z - z_bottom).max(0.0)),
        };
        let wall_height = Some((wall_top - floor_z).max(0.0));
        let mut ops = Vec::new();
        for (i, (outer, holes)) in group_outer_and_holes(&outer_contours, &id)?
            .into_iter()
            .enumerate()
        {
            ops.push(BodyOp::Extrude {
                id: format!("shell-stock:{i}"),
                outer: ExactRing::from_polygon(&outer),
                holes: holes.iter().map(|h| ExactRing::from_polygon(h)).collect(),
                z_min: stock_z_min,
                z_max: wall_top,
                semantic: None,
            });
            if wall_top > floor_z {
                let raw_inner = offset_polygon(&outer, -wall_thickness, &id)?;
                let (inner, exact) = if let Some(radius) = cavity_corner_radius {
                    if let Some(((_, sampled), (_, exact_rings))) =
                        fillet_profile_with_arcs(&outer, &raw_inner, &outer, radius, false)
                    {
                        (sampled, exact_rings)
                    } else {
                        (raw_inner.clone(), Vec::new())
                    }
                } else {
                    (raw_inner.clone(), Vec::new())
                };
                // exact rings correspond per cavity; store exact when available
                for (j, points) in inner.iter().enumerate() {
                    let ring = if let Some(er) = exact.get(j) {
                        if has_arcs(er) {
                            er.clone()
                        } else {
                            ExactRing::from_polygon(points)
                        }
                    } else {
                        ExactRing::from_polygon(points)
                    };
                    ops.push(BodyOp::SubtractPrism {
                        id: format!("cavity:{i}:{j}"),
                        ring,
                        z_min: floor_z,
                        z_max: wall_top,
                        semantic: None,
                    });
                }
                // holes through stock
                for (j, hole) in holes.iter().enumerate() {
                    ops.push(BodyOp::SubtractPrism {
                        id: format!("stock-hole:{i}:{j}"),
                        ring: ExactRing::from_polygon(hole),
                        z_min: stock_z_min,
                        z_max: wall_top,
                        semantic: None,
                    });
                }
            }
        }
        let body = CaseBody {
            id: id.clone(),
            name: name.into(),
            board_id: board_id.into(),
            role: BodyRole::BottomCase,
            explosion_group: None,
            pose: Pose3::IDENTITY,
            ops: Vec::new(),
            allow_multi_shell: outer_contours.iter().filter(|c| !c.hole).count() > 1,
            thickness: body_thickness,
            material_id: None,
            z: body_z,
            wall_height,
            wall_thickness: Some(wall_thickness),
            pcb_source: None,
        };
        Ok(Self {
            revision,
            body,
            contours: outer_contours,
            ops,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn multi_band_shell(
        revision: u64,
        id: impl Into<String>,
        name: impl Into<String>,
        board_id: impl Into<String>,
        role: BodyRole,
        z_base: f64,
        thickness: f64,
        wall_height: Option<f64>,
        wall_thickness: Option<f64>,
        contours: Vec<Contour>,
    ) -> Self {
        let id = id.into();
        let body = CaseBody {
            id: id.clone(),
            name: name.into(),
            board_id: board_id.into(),
            role,
            explosion_group: None,
            pose: Pose3::IDENTITY,
            ops: Vec::new(),
            allow_multi_shell: contours.iter().filter(|c| !c.hole).count() > 1,
            thickness,
            material_id: None,
            z: Some(z_base),
            wall_height,
            wall_thickness,
            pcb_source: None,
        };
        Self {
            revision,
            body,
            contours,
            ops: Vec::new(),
        }
    }

    pub fn extrude_band(
        &mut self,
        id_prefix: &str,
        contours: &[Contour],
        z_min: f64,
        z_max: f64,
        hole_fillet_radius: Option<f64>,
    ) -> Result<&mut Self, String> {
        if z_max <= z_min {
            return Ok(self);
        }
        for (i, (outer, holes)) in group_outer_and_holes(contours, id_prefix)?
            .into_iter()
            .enumerate()
        {
            let outer_ring = ExactRing::from_polygon(&outer);
            let hole_rings: Vec<ExactRing> =
                holes.iter().map(|h| ExactRing::from_polygon(h)).collect();
            let _ = hole_fillet_radius;
            let base = unique_op_id(&self.ops, &format!("{id_prefix}:{i}"));
            self.ops.push(BodyOp::Extrude {
                id: base,
                outer: outer_ring,
                holes: hole_rings,
                z_min,
                z_max,
                semantic: None,
            });
        }
        Ok(self)
    }

    /// Append a pre-built `BodyOp` verbatim (used for feature-op emission
    /// already lowered elsewhere so their IDs survive).
    pub fn push_op(&mut self, op: BodyOp) {
        let id = op.id().to_string();
        let base = unique_op_id(&self.ops, &id);
        let op = match op {
            BodyOp::Extrude {
                outer,
                holes,
                z_min,
                z_max,
                semantic,
                ..
            } => BodyOp::Extrude {
                id: base,
                outer,
                holes,
                z_min,
                z_max,
                semantic,
            },
            BodyOp::UnionPrism {
                ring,
                z_min,
                z_max,
                allow_exterior,
                semantic,
                ..
            } => BodyOp::UnionPrism {
                id: base,
                ring,
                z_min,
                z_max,
                allow_exterior,
                semantic,
            },
            BodyOp::SubtractPrism {
                ring,
                z_min,
                z_max,
                semantic,
                ..
            } => BodyOp::SubtractPrism {
                id: base,
                ring,
                z_min,
                z_max,
                semantic,
            },
            BodyOp::UnionCylinder {
                at,
                radius,
                z_min,
                z_max,
                semantic,
                ..
            } => BodyOp::UnionCylinder {
                id: base,
                at,
                radius,
                z_min,
                z_max,
                semantic,
            },
            BodyOp::SubtractCylinder {
                at,
                radius,
                z_min,
                z_max,
                semantic,
                ..
            } => BodyOp::SubtractCylinder {
                id: base,
                at,
                radius,
                z_min,
                z_max,
                semantic,
            },
            BodyOp::SubtractCone {
                at,
                r_bottom,
                r_top,
                z_min,
                z_max,
                semantic,
                ..
            } => BodyOp::SubtractCone {
                id: base,
                at,
                r_bottom,
                r_top,
                z_min,
                z_max,
                semantic,
            },
            other => {
                // `push_op` is only for stock and feature ops; unreachable for
                // anything else, so keep the distinct non-stock ops verbatim.
                let id = base;
                match other {
                    BodyOp::StepRabbet {
                        ring,
                        z_min,
                        z_max,
                        inset,
                        semantic,
                        ..
                    } => BodyOp::StepRabbet {
                        id,
                        ring,
                        z_min,
                        z_max,
                        inset,
                        semantic,
                    },
                    BodyOp::ClipPlane {
                        origin,
                        normal,
                        semantic,
                        ..
                    } => BodyOp::ClipPlane {
                        id,
                        origin,
                        normal,
                        semantic,
                    },
                    BodyOp::CrossBore {
                        origin,
                        axis,
                        radius,
                        depth,
                        semantic,
                        ..
                    } => BodyOp::CrossBore {
                        id,
                        origin,
                        axis,
                        radius,
                        depth,
                        semantic,
                    },
                    BodyOp::PerimeterChamfer {
                        size,
                        top,
                        semantic,
                        ..
                    } => BodyOp::PerimeterChamfer {
                        id,
                        size,
                        top,
                        semantic,
                    },
                    BodyOp::SubtractSlopedPocket {
                        ring,
                        z_max,
                        floor_origin,
                        floor_normal,
                        semantic,
                        ..
                    } => BodyOp::SubtractSlopedPocket {
                        id,
                        ring,
                        z_max,
                        floor_origin,
                        floor_normal,
                        semantic,
                    },
                    BodyOp::Extrude { .. }
                    | BodyOp::UnionPrism { .. }
                    | BodyOp::SubtractPrism { .. }
                    | BodyOp::UnionCylinder { .. }
                    | BodyOp::SubtractCylinder { .. }
                    | BodyOp::SubtractCone { .. } => {
                        unreachable!("non-stock arm only handles sculpting ops")
                    }
                }
            }
        };
        self.ops.push(op);
    }

    /// Append an extruded ring with explicit holes (for interior stock
    /// restoration inside an alignment groove, which the typed helpers
    /// cannot express).
    pub fn extrude_ring(
        &mut self,
        id: impl Into<String>,
        outer: ExactRing,
        holes: Vec<ExactRing>,
        z_min: f64,
        z_max: f64,
    ) {
        let base = unique_op_id(&self.ops, &id.into());
        self.ops.push(BodyOp::Extrude {
            id: base,
            outer,
            holes,
            z_min,
            z_max,
            semantic: None,
        });
    }

    pub fn subtract_filleted_cavities(
        &mut self,
        id_prefix: &str,
        outer: &[Contour],
        cavities: &[Contour],
        z_min: f64,
        z_max: f64,
        corner_radius: Option<f64>,
    ) -> &mut Self {
        // collect cavity point sets
        let _ = (outer, corner_radius);
        for (i, c) in cavities.iter().enumerate() {
            let base = unique_op_id(&self.ops, &format!("{id_prefix}:{i}"));
            self.ops.push(BodyOp::SubtractPrism {
                id: base,
                ring: ExactRing::from_polygon(&c.points),
                z_min,
                z_max,
                semantic: None,
            });
        }
        self
    }

    pub fn add_alignment_tongue(&mut self, outer: &[Contour], lip: LipStepSpec) -> &mut Self {
        // The tongue rises exactly `height`; vertical clearance belongs to
        // the mating rabbet, which must clear the tongue tip.
        let depth = lip.height;
        for (i, contour) in outer.iter().enumerate() {
            let base = unique_op_id(&self.ops, &format!("alignment-tongue:{i}"));
            self.ops.push(BodyOp::StepRabbet {
                id: base,
                ring: ExactRing::from_polygon(&contour.points),
                z_min: lip.seam_z,
                z_max: lip.seam_z + depth,
                inset: lip.width,
                semantic: None,
            });
        }
        self
    }

    pub fn add_alignment_rabbet(
        &mut self,
        outer: &[Contour],
        _top_holes: &[ExactRing],
        lip: LipStepSpec,
        _restore_inner_offset: Option<f64>,
    ) -> Result<&mut Self, String> {
        let depth = lip.height + lip.vertical_clearance;
        let inset = -(lip.width + lip.radial_clearance);
        for (i, contour) in outer.iter().enumerate() {
            let base = unique_op_id(&self.ops, &format!("alignment-rabbet:{i}"));
            self.ops.push(BodyOp::StepRabbet {
                id: base,
                ring: ExactRing::from_polygon(&contour.points),
                z_min: lip.seam_z,
                z_max: lip.seam_z + depth,
                inset,
                semantic: None,
            });
        }
        Ok(self)
    }

    pub fn union_prism(
        &mut self,
        id_hint: &str,
        ring: ExactRing,
        z_min: f64,
        z_max: f64,
        allow_exterior: bool,
        semantic: Option<FeatureSemantic>,
    ) -> &mut Self {
        let base = unique_op_id(&self.ops, id_hint);
        self.ops.push(BodyOp::UnionPrism {
            id: base,
            ring,
            z_min,
            z_max,
            allow_exterior,
            semantic,
        });
        self
    }

    pub fn subtract_prism(
        &mut self,
        id_hint: &str,
        ring: ExactRing,
        z_min: f64,
        z_max: f64,
        semantic: Option<FeatureSemantic>,
    ) -> &mut Self {
        let base = unique_op_id(&self.ops, id_hint);
        self.ops.push(BodyOp::SubtractPrism {
            id: base,
            ring,
            z_min,
            z_max,
            semantic,
        });
        self
    }

    pub fn union_cylinder(
        &mut self,
        id_hint: &str,
        at: Vec2,
        radius: f64,
        z_min: f64,
        z_max: f64,
        semantic: Option<FeatureSemantic>,
    ) -> &mut Self {
        let base = unique_op_id(&self.ops, id_hint);
        self.ops.push(BodyOp::UnionCylinder {
            id: base,
            at,
            radius,
            z_min,
            z_max,
            semantic,
        });
        self
    }

    pub fn subtract_cylinder(
        &mut self,
        id_hint: &str,
        at: Vec2,
        radius: f64,
        z_min: f64,
        z_max: f64,
        semantic: Option<FeatureSemantic>,
    ) -> &mut Self {
        let base = unique_op_id(&self.ops, id_hint);
        self.ops.push(BodyOp::SubtractCylinder {
            id: base,
            at,
            radius,
            z_min,
            z_max,
            semantic,
        });
        self
    }

    #[allow(clippy::too_many_arguments)]
    pub fn subtract_cone(
        &mut self,
        id_hint: &str,
        at: Vec2,
        r_bottom: f64,
        r_top: f64,
        z_min: f64,
        z_max: f64,
        semantic: Option<FeatureSemantic>,
    ) -> &mut Self {
        let base = unique_op_id(&self.ops, id_hint);
        self.ops.push(BodyOp::SubtractCone {
            id: base,
            at,
            r_bottom,
            r_top,
            z_min,
            z_max,
            semantic,
        });
        self
    }

    pub fn with_pose(mut self, pose: Pose3) -> Self {
        self.body.pose = pose;
        self
    }

    pub fn with_explosion_group(mut self, group: Option<ExplosionGroup>) -> Self {
        self.body.explosion_group = group;
        self
    }

    pub fn build(mut self) -> CaseIR {
        self.body.ops = self.ops.clone();
        // contours metadata
        CaseIR {
            revision: self.revision,
            body: self.body,
            contours: self.contours,
        }
    }

    pub fn rebuild_flat_extrudes(
        body: &mut CaseIR,
        new_contours: Vec<Contour>,
    ) -> Result<(), String> {
        // preserve non-Extrude ops
        let preserved: Vec<BodyOp> = body
            .body
            .ops
            .iter()
            .filter(|op| !matches!(op, BodyOp::Extrude { .. }))
            .cloned()
            .collect();
        // rebuild extrudes from new_contours using body z/thickness
        let z = body.body.z.unwrap_or(0.0);
        let thickness = body.body.thickness;
        let id = body.body.id.clone();
        let mut new_ops: Vec<BodyOp> = Vec::new();
        for (i, (outer, holes)) in group_outer_and_holes(&new_contours, &id)?
            .into_iter()
            .enumerate()
        {
            new_ops.push(BodyOp::Extrude {
                id: format!("plate:{i}"),
                outer: ExactRing::from_polygon(&outer),
                holes: holes.iter().map(|h| ExactRing::from_polygon(h)).collect(),
                z_min: z,
                z_max: z + thickness,
                semantic: None,
            });
        }
        new_ops.extend(preserved);
        body.body.ops = new_ops;
        body.contours = new_contours;
        Ok(())
    }
    pub fn push_support_prism(
        ops: &mut Vec<BodyOp>,
        id: String,
        points: Vec<Vec2>,
        z: f64,
        height: f64,
        semantic: Option<FeatureSemantic>,
    ) {
        ops.push(BodyOp::UnionPrism {
            semantic,
            id,
            ring: ExactRing::from_polygon(&points),
            z_min: z,
            z_max: z + height,
            allow_exterior: false,
        });
    }

    pub fn push_round_seat(
        ops: &mut Vec<BodyOp>,
        id: String,
        at: Vec2,
        z: f64,
        height: f64,
        diameter: f64,
        semantic: Option<FeatureSemantic>,
    ) {
        ops.push(BodyOp::SubtractCylinder {
            semantic,
            id,
            at,
            radius: diameter / 2.0,
            z_min: z,
            z_max: z + height,
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push_conical_seat(
        ops: &mut Vec<BodyOp>,
        id: String,
        at: Vec2,
        z: f64,
        height: f64,
        diameter: f64,
        end_diameter: f64,
        semantic: Option<FeatureSemantic>,
    ) {
        if diameter == end_diameter {
            ops.push(BodyOp::SubtractCylinder {
                semantic,
                id,
                at,
                radius: diameter / 2.0,
                z_min: z,
                z_max: z + height,
            });
        } else {
            ops.push(BodyOp::SubtractCone {
                semantic,
                id,
                at,
                r_bottom: diameter / 2.0,
                r_top: end_diameter / 2.0,
                z_min: z,
                z_max: z + height,
            });
        }
    }

    pub fn push_prism_pocket(
        ops: &mut Vec<BodyOp>,
        id: String,
        ring: ExactRing,
        z: f64,
        height: f64,
        semantic: Option<FeatureSemantic>,
    ) {
        ops.push(BodyOp::SubtractPrism {
            semantic,
            id,
            ring,
            z_min: z,
            z_max: z + height,
        });
    }

    pub fn push_opening(
        ops: &mut Vec<BodyOp>,
        id: String,
        points: Vec<Vec2>,
        z: f64,
        height: f64,
        semantic: Option<FeatureSemantic>,
    ) {
        ops.push(BodyOp::SubtractPrism {
            semantic,
            id,
            ring: ExactRing::from_polygon(&points),
            z_min: z,
            z_max: z + height,
        });
    }
}

pub fn has_arcs(ring: &ExactRing) -> bool {
    ring.segments
        .iter()
        .any(|s| matches!(s, RingSegment::Arc { .. }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::rectangle;

    #[test]
    fn flat_plate_emits_extrude() {
        let contours = vec![rectangle(0.0, 0.0, 10.0, 10.0)];
        let builder = ShellBuilder::flat_plate(
            1,
            "p",
            "plate",
            "board",
            BodyRole::Plate,
            0.0,
            2.0,
            contours.clone(),
        )
        .unwrap();
        let ir = builder.build();
        assert!(!ir.body.ops.is_empty());
        assert!(
            ir.body
                .ops
                .iter()
                .all(|op| matches!(op, BodyOp::Extrude { .. }))
        );
    }

    #[test]
    fn walled_tub_emits_stock_and_cavity() {
        let contours = vec![rectangle(0.0, 0.0, 10.0, 10.0)];
        let builder = ShellBuilder::walled_tub(
            1,
            "b",
            "bottom",
            "board",
            0.0,
            1.0,
            3.0,
            1.0,
            Some(0.5),
            None,
            contours,
        )
        .unwrap();
        let ir = builder.build();
        assert!(
            ir.body
                .ops
                .iter()
                .any(|op| matches!(op, BodyOp::Extrude { .. }))
        );
        assert!(
            ir.body
                .ops
                .iter()
                .any(|op| matches!(op, BodyOp::SubtractPrism { .. }))
        );
    }

    #[test]
    fn multi_band_shell_stores_contours() {
        let contours = vec![rectangle(0.0, 0.0, 10.0, 10.0)];
        let builder = ShellBuilder::multi_band_shell(
            1,
            "t",
            "top",
            "board",
            BodyRole::TopCase,
            0.0,
            2.0,
            Some(3.0),
            Some(1.0),
            contours.clone(),
        );
        let ir = builder.build();
        assert_eq!(ir.contours, contours);
    }

    #[test]
    fn subtract_filleted_cavities_pushes_ops() {
        let contours = vec![rectangle(0.0, 0.0, 10.0, 10.0)];
        let mut builder = ShellBuilder::flat_plate(
            1,
            "p",
            "plate",
            "board",
            BodyRole::Plate,
            0.0,
            2.0,
            contours.clone(),
        )
        .unwrap();
        let cav = vec![rectangle(2.0, 2.0, 4.0, 4.0)];
        builder.subtract_filleted_cavities("cav", &contours, &cav, 0.0, 2.0, Some(0.5));
        let ir = builder.build();
        assert!(
            ir.body
                .ops
                .iter()
                .any(|op| matches!(op, BodyOp::SubtractPrism { .. }))
        );
    }

    #[test]
    fn tongue_and_rabbet_emit_step_rabbet() {
        let contours = vec![rectangle(0.0, 0.0, 10.0, 10.0)];
        let mut builder = ShellBuilder::flat_plate(
            1,
            "p",
            "plate",
            "board",
            BodyRole::Plate,
            0.0,
            2.0,
            contours.clone(),
        )
        .unwrap();
        let lip = LipStepSpec {
            seam_z: 1.0,
            height: 1.0,
            width: 0.5,
            radial_clearance: 0.1,
            vertical_clearance: 0.2,
        };
        builder.add_alignment_tongue(&contours, lip);
        let ir = builder.build();
        assert!(
            ir.body
                .ops
                .iter()
                .any(|op| matches!(op, BodyOp::StepRabbet { .. }))
        );
    }

    #[test]
    fn rebuild_flat_extrudes_preserves_non_extrude() {
        let contours = vec![rectangle(0.0, 0.0, 10.0, 10.0)];
        let mut builder = ShellBuilder::flat_plate(
            1,
            "p",
            "plate",
            "board",
            BodyRole::Plate,
            0.0,
            2.0,
            contours.clone(),
        )
        .unwrap();
        builder.subtract_cylinder("hole", Vec2 { x: 5.0, y: 5.0 }, 1.0, 0.0, 2.0, None);
        let mut ir = builder.build();
        let new_contours = vec![rectangle(0.0, 0.0, 12.0, 12.0)];
        ShellBuilder::rebuild_flat_extrudes(&mut ir, new_contours).unwrap();
        assert!(
            ir.body
                .ops
                .iter()
                .any(|op| matches!(op, BodyOp::SubtractCylinder { .. }))
        );
        assert!(
            ir.body
                .ops
                .iter()
                .any(|op| matches!(op, BodyOp::Extrude { .. }))
        );
    }
}
