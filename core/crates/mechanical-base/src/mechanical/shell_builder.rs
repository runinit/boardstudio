//! Unified parametric `ShellBuilder` emitting arc-preserving `BodyOp`s.
use crate::case::{filleted_exact_rings, group_outer_and_holes, offset_polygon};
use crate::mechanical::tilt::ResolvedUnderside;
use crate::model::*;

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
        // An empty outline still yields a metadata body (generation is
        // blocked upstream by `frame-outline`); only grouped contours emit ops.
        let ops = if contours.is_empty() {
            Vec::new()
        } else {
            Self::grouped_extrude_ops(&contours, &id, z, z + thickness, "plate")?
        };
        let body = CaseBody {
            id,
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
                for (j, ring) in filleted_exact_rings(&outer, &raw_inner, cavity_corner_radius)
                    .into_iter()
                    .enumerate()
                {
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
            id,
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
        contours: Vec<Contour>,
    ) -> Self {
        let body = CaseBody {
            id: id.into(),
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
    ) -> Result<&mut Self, String> {
        if z_max <= z_min {
            return Ok(self);
        }
        for op in crate::case::grouped_extrude_ops(contours, id_prefix, id_prefix, z_min, z_max)? {
            let BodyOp::Extrude {
                id, outer, holes, ..
            } = op
            else {
                continue;
            };
            let base = unique_op_id_in_ops(&self.ops, &id);
            self.ops.push(BodyOp::Extrude {
                id: base,
                outer,
                holes,
                z_min,
                z_max,
                semantic: None,
            });
        }
        Ok(self)
    }

    /// Append a pre-built `BodyOp` verbatim (used for feature-op emission
    /// already lowered elsewhere so their IDs survive).
    pub fn push_op(&mut self, mut op: BodyOp) {
        *op.id_mut() = unique_op_id_in_ops(&self.ops, op.id());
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
        let base = unique_op_id_in_ops(&self.ops, &id.into());
        self.ops.push(BodyOp::Extrude {
            id: base,
            outer,
            holes,
            z_min,
            z_max,
            semantic: None,
        });
    }

    pub fn add_alignment_tongue(&mut self, outer: &[Contour], lip: LipStepSpec) -> &mut Self {
        // The tongue rises exactly `height`; vertical clearance belongs to
        // the mating rabbet, which must clear the tongue tip.
        let depth = lip.height;
        for (i, contour) in outer.iter().enumerate() {
            let base = unique_op_id_in_ops(&self.ops, &format!("alignment-tongue:{i}"));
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
            let base = unique_op_id_in_ops(&self.ops, &format!("alignment-rabbet:{i}"));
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

    pub fn subtract_prism(
        &mut self,
        id_hint: &str,
        ring: ExactRing,
        z_min: f64,
        z_max: f64,
        semantic: Option<FeatureSemantic>,
    ) -> &mut Self {
        let base = unique_op_id_in_ops(&self.ops, id_hint);
        self.ops.push(BodyOp::SubtractPrism {
            id: base,
            ring,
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
        let base = unique_op_id_in_ops(&self.ops, id_hint);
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

    pub fn with_pose(mut self, pose: Pose3) -> Self {
        self.body.pose = pose;
        self
    }

    pub fn build(mut self) -> CaseIR {
        self.body.ops = self.ops;
        CaseIR {
            revision: self.revision,
            body: self.body,
            contours: self.contours,
        }
    }

    /// Grouped `Extrude` ops for a flat stock layer: see
    /// [`crate::case::grouped_extrude_ops`].
    pub fn grouped_extrude_ops(
        contours: &[Contour],
        body_id: &str,
        z_min: f64,
        z_max: f64,
        id_prefix: &str,
    ) -> Result<Vec<BodyOp>, String> {
        crate::case::grouped_extrude_ops(contours, body_id, id_prefix, z_min, z_max)
    }

    /// Rewrite the holes of a walled body's stock `Extrude` ops from
    /// adjusted contours (e.g. an opening allowance), keeping every
    /// extrude's outer, Z span and the body's other ops untouched. Each
    /// extrude is matched 1-to-1 geometrically to a grouped outer contour.
    pub fn rewrite_extrude_holes(
        body: &mut CaseIR,
        new_contours: &[Contour],
    ) -> Result<(), String> {
        let grouped = group_outer_and_holes(new_contours, &body.body.id)?;
        let extrude_polys: Vec<(usize, Vec<Vec2>)> = body
            .body
            .ops
            .iter()
            .enumerate()
            .filter_map(|(op_idx, op)| match op {
                BodyOp::Extrude { outer, .. } => {
                    Some((op_idx, crate::geometry::tessellate_exact_ring(outer, 0.005)))
                }
                _ => None,
            })
            .collect();
        if extrude_polys.len() != grouped.len() {
            return Err(format!(
                "Case body '{}' has {} stock extrudes for {} grouped outlines",
                body.body.id,
                extrude_polys.len(),
                grouped.len()
            ));
        }
        let mut matched_group: Vec<Option<usize>> = vec![None; extrude_polys.len()];
        let mut used_group = vec![false; grouped.len()];
        // Pass 1: exact outer ring match.
        for (slot, (_, extrude_poly)) in extrude_polys.iter().enumerate() {
            if let Some(gi) = (0..grouped.len()).find(|&gi| {
                !used_group[gi] && crate::geometry2d::same_ring_points(extrude_poly, &grouped[gi].0)
            }) {
                used_group[gi] = true;
                matched_group[slot] = Some(gi);
            }
        }
        // Pass 2: unique overlap match for CNC-relieved outer contours.
        for (slot, (_, extrude_poly)) in extrude_polys.iter().enumerate() {
            if matched_group[slot].is_some() {
                continue;
            }
            let candidates: Vec<usize> = (0..grouped.len())
                .filter(|&gi| {
                    !used_group[gi] && crate::geometry2d::overlaps(extrude_poly, &grouped[gi].0)
                })
                .collect();
            if candidates.len() != 1 {
                return Err(format!(
                    "Case body '{}' stock extrude {} matched {} grouped outlines (expected 1)",
                    body.body.id,
                    slot,
                    candidates.len()
                ));
            }
            let gi = candidates[0];
            used_group[gi] = true;
            matched_group[slot] = Some(gi);
        }
        for (slot, (op_idx, _)) in extrude_polys.iter().enumerate() {
            let gi = matched_group[slot].ok_or_else(|| {
                format!(
                    "Case body '{}' stock extrude {} failed to match a grouped outline",
                    body.body.id, slot
                )
            })?;
            if let BodyOp::Extrude { holes, .. } = &mut body.body.ops[*op_idx] {
                holes.clear();
                holes.extend(grouped[gi].1.iter().map(|h| ExactRing::from_polygon(h)));
            }
        }
        // Keep the body's existing outer contours (a CNC-relieved outline
        // must survive an allowance rewrite); only hole contours follow the
        // adjusted set.
        let mut contours: Vec<Contour> = body
            .contours
            .iter()
            .filter(|contour| !contour.hole)
            .cloned()
            .collect();
        contours.extend(new_contours.iter().filter(|contour| contour.hole).cloned());
        body.contours = contours;
        Ok(())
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
        let mut new_ops =
            Self::grouped_extrude_ops(&new_contours, &body.body.id, z, z + thickness, "plate")?;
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

pub use crate::case::has_arcs;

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
    fn rewrite_extrude_holes_keeps_existing_outer_contours() {
        // A CNC-relieved (widened) outer must survive an allowance rewrite:
        // only the stock holes and hole contours follow the adjusted set.
        let widened = rectangle(-1.0, -1.0, 12.0, 12.0);
        let nominal = rectangle(0.0, 0.0, 10.0, 10.0);
        let mut hole = rectangle(2.0, 2.0, 4.0, 4.0);
        hole.hole = true;
        let builder = ShellBuilder::flat_plate(
            1,
            "plate",
            "plate",
            "board",
            BodyRole::Plate,
            0.0,
            2.0,
            vec![widened.clone(), hole.clone()],
        )
        .unwrap();
        let mut ir = builder.build();
        let mut grown_hole = rectangle(1.5, 1.5, 5.0, 5.0);
        grown_hole.hole = true;
        ShellBuilder::rewrite_extrude_holes(&mut ir, &[nominal, grown_hole.clone()]).unwrap();
        assert_eq!(ir.contours[0], widened, "outer contour must be preserved");
        assert_eq!(ir.contours[1], grown_hole, "hole contour must be adjusted");
        let BodyOp::Extrude { outer, holes, .. } = &ir.body.ops[0] else {
            panic!("expected stock extrude");
        };
        assert_eq!(*outer, ExactRing::from_polygon(&widened.points));
        assert_ne!(holes[0], ExactRing::from_polygon(&hole.points));
    }

    #[test]
    fn rewrite_extrude_holes_matches_reordered_and_cnc_relieved_shells() {
        let left_widened = rectangle(-1.0, -1.0, 12.0, 12.0);
        let left_nominal = rectangle(0.0, 0.0, 10.0, 10.0);
        let mut left_hole = rectangle(2.0, 2.0, 4.0, 4.0);
        left_hole.hole = true;

        let right_nominal = rectangle(30.0, 0.0, 40.0, 10.0);
        let mut right_hole = rectangle(32.0, 2.0, 36.0, 6.0);
        right_hole.hole = true;

        // Ops carry [right, left] while new_contours arrives in [left, right] order.
        let mut builder = ShellBuilder::multi_band_shell(
            1,
            "plate",
            "plate",
            "board",
            BodyRole::Plate,
            0.0,
            2.0,
            vec![right_nominal.clone(), left_widened.clone()],
        );
        builder
            .extrude_band(
                "shell-stock",
                std::slice::from_ref(&right_nominal),
                0.0,
                2.0,
            )
            .unwrap();
        builder
            .extrude_band("shell-stock", std::slice::from_ref(&left_widened), 0.0, 2.0)
            .unwrap();
        let mut ir = builder.build();

        ShellBuilder::rewrite_extrude_holes(
            &mut ir,
            &[
                left_nominal,
                left_hole.clone(),
                right_nominal.clone(),
                right_hole.clone(),
            ],
        )
        .unwrap();

        let extrudes: Vec<&BodyOp> = ir
            .body
            .ops
            .iter()
            .filter(|op| matches!(op, BodyOp::Extrude { .. }))
            .collect();
        assert_eq!(extrudes.len(), 2);
        let BodyOp::Extrude {
            outer: right_out,
            holes: right_holes,
            ..
        } = extrudes[0]
        else {
            unreachable!()
        };
        let BodyOp::Extrude {
            outer: left_out,
            holes: left_holes,
            ..
        } = extrudes[1]
        else {
            unreachable!()
        };
        assert_eq!(*right_out, ExactRing::from_polygon(&right_nominal.points));
        assert_eq!(right_holes.len(), 1);
        assert!(crate::geometry2d::same_ring_points(
            &crate::geometry::tessellate_exact_ring(&right_holes[0], 0.005),
            &right_hole.points
        ));
        assert_eq!(*left_out, ExactRing::from_polygon(&left_widened.points));
        assert_eq!(left_holes.len(), 1);
        assert!(crate::geometry2d::same_ring_points(
            &crate::geometry::tessellate_exact_ring(&left_holes[0], 0.005),
            &left_hole.points
        ));
    }

    #[test]
    fn rewrite_extrude_holes_errors_atomically_on_unmatched_outer() {
        let left = rectangle(0.0, 0.0, 10.0, 10.0);
        let mut left_hole = rectangle(2.0, 2.0, 4.0, 4.0);
        left_hole.hole = true;
        let right = rectangle(30.0, 0.0, 40.0, 10.0);
        let disjoint = rectangle(100.0, 0.0, 110.0, 10.0);
        let mut disjoint_hole = rectangle(102.0, 2.0, 106.0, 6.0);
        disjoint_hole.hole = true;

        let ir = ShellBuilder::flat_plate(
            1,
            "plate",
            "plate",
            "board",
            BodyRole::Plate,
            0.0,
            2.0,
            vec![left.clone(), left_hole.clone(), right.clone()],
        )
        .unwrap()
        .build();
        let original = ir.clone();
        let mut candidate = ir;
        let err = ShellBuilder::rewrite_extrude_holes(
            &mut candidate,
            &[left, left_hole, disjoint, disjoint_hole],
        )
        .unwrap_err();
        assert!(err.contains("matched 0 grouped outlines"), "{err}");
        assert_eq!(candidate, original, "body must remain unmutated on error");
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
            contours.clone(),
        );
        let ir = builder.build();
        assert_eq!(ir.contours, contours);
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
