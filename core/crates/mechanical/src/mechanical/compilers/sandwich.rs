//! Consecutive sandwich layers with a shared through-bolt pattern.
use super::two_piece::{frame_profile, inset_windows, outer_rings, reserve_fastener_material};
use super::{
    ArchitectureCompiler, CompileContext, CompiledEnclosure, apply_opening_allowance,
    closure_joint, push_issue,
};
use crate::mechanical::{joints::JointKind, placement, plate_case_ir};
use crate::model::*;

pub(super) struct SandwichCompiler {
    pub(super) layers: Vec<StackLayerSpec>,
}

impl ArchitectureCompiler for SandwichCompiler {
    fn name(&self) -> &'static str {
        "sandwich"
    }

    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure {
        let mut out = CompiledEnclosure::default();
        if self.layers.is_empty()
            || self
                .layers
                .iter()
                .any(|layer| !layer.thickness.is_finite() || layer.thickness <= 0.0)
        {
            push_issue(
                &mut out,
                "sandwich-layers",
                Severity::Error,
                "A sandwich requires layers with finite positive thickness.",
                vec![],
            );
            return out;
        }

        let anchor = self
            .layers
            .iter()
            .position(|layer| layer.kind == StackLayerKind::SwitchPlate);
        let mut elevations = vec![ctx.datums.bottom_z; self.layers.len() + 1];
        let start = anchor.unwrap_or(0);
        if anchor.is_some() {
            elevations[start] = ctx.datums.plate_bottom;
            for index in (0..start).rev() {
                elevations[index] = elevations[index + 1] - self.layers[index].thickness;
            }
        }
        for index in start..self.layers.len() {
            elevations[index + 1] = elevations[index] + self.layers[index].thickness;
        }
        if elevations
            .windows(2)
            .any(|pair| !pair[0].is_finite() || !pair[1].is_finite() || pair[0] >= pair[1])
        {
            push_issue(
                &mut out,
                "sandwich-elevations",
                Severity::Error,
                "Sandwich layers must advance to distinct finite elevations.",
                vec![],
            );
            return out;
        }

        let low = elevations[0];
        let high = elevations[self.layers.len()];
        let occupied_bottom = ctx
            .component_volumes
            .iter()
            .filter(|(_, volume)| volume.z < ctx.datums.pcb_top)
            .fold(ctx.datums.pcb_bottom, |acc, (_, volume)| acc.min(volume.z));
        let occupied_top = ctx.datums.pcb_top;
        let outer = outer_rings(ctx.frame_contours);
        let config = ctx.config;
        let bolts = config.closure_mounts.clone().unwrap_or_else(|| {
            placement::closures(config, ctx.contours, &outer, ctx.keepouts, high - low)
        });

        for (index, spec) in self.layers.iter().enumerate() {
            let (id, role, inset) = match spec.kind {
                StackLayerKind::ClosedPlate if index == 0 => {
                    ("bottom".into(), BodyRole::BottomCase, None)
                }
                StackLayerKind::ClosedPlate | StackLayerKind::OpenMidFrame => {
                    let role = if index == self.layers.len() - 1 {
                        BodyRole::TopCase
                    } else {
                        BodyRole::MidLayer
                    };
                    let inset = (spec.kind == StackLayerKind::OpenMidFrame)
                        .then_some(spec.inset.unwrap_or(config.wall_thickness));
                    (format!("layer:{}", spec.id), role, inset)
                }
                StackLayerKind::Diffuser => {
                    (format!("layer:{}", spec.id), BodyRole::MidLayer, spec.inset)
                }
                StackLayerKind::SwitchPlate => (
                    if Some(index) == anchor {
                        "plate".into()
                    } else {
                        format!("layer:{}", spec.id)
                    },
                    BodyRole::Plate,
                    None,
                ),
            };
            let z = elevations[index];
            let is_solid_plate = matches!(
                spec.kind,
                StackLayerKind::ClosedPlate | StackLayerKind::Diffuser
            ) && inset.is_none();
            if is_solid_plate
                && z < occupied_top - 1e-6
                && z + spec.thickness > occupied_bottom + 1e-6
            {
                push_issue(
                    &mut out,
                    "sandwich-occupied-z",
                    Severity::Error,
                    &format!(
                        "Solid sandwich layer '{}' ({:.2}..{:.2} mm) overlaps the occupied PCB/component band ({:.2}..{:.2} mm).",
                        spec.name,
                        z,
                        z + spec.thickness,
                        occupied_bottom,
                        occupied_top
                    ),
                    vec![id.clone()],
                );
            }
            let contours = if role == BodyRole::Plate {
                ctx.plate_contours.to_vec()
            } else if let Some(inset) = inset {
                if inset <= 0.0 || !inset.is_finite() {
                    push_issue(
                        &mut out,
                        "sandwich-inset",
                        Severity::Error,
                        "A sandwich frame requires a finite positive wall inset.",
                        vec![id],
                    );
                    return out;
                }
                let mut windows = match inset_windows(&outer, inset, &id) {
                    Ok(windows) => windows,
                    Err(message) => {
                        push_issue(
                            &mut out,
                            "sandwich-inset",
                            Severity::Error,
                            &message,
                            vec![id],
                        );
                        return out;
                    }
                };
                for bolt in &bolts {
                    reserve_fastener_material(&mut windows, bolt);
                }
                frame_profile(&outer, &windows)
            } else {
                outer.clone()
            };
            let mut layer = plate_case_ir(
                ctx.document.revision,
                &id,
                &spec.name,
                &config.board_id,
                Some(z),
                spec.thickness,
                contours,
            );
            layer.body.role = Some(role);
            layer.body.explosion_group = match role {
                BodyRole::TopCase => Some(ExplosionGroup::TopShell),
                BodyRole::Plate => Some(ExplosionGroup::Plate),
                BodyRole::BottomCase => Some(ExplosionGroup::BottomShell),
                _ => None,
            };
            // Clip manual/profile openings into each overlapping sandwich layer (B2).
            let (manual_openings, _) = super::enclosure_openings(ctx, false);
            for opening in manual_openings {
                let lo = opening.z.max(z);
                let hi = (opening.z + opening.height).min(z + spec.thickness);
                if hi > lo {
                    layer
                        .body
                        .openings
                        .get_or_insert_with(Vec::new)
                        .push(CaseOpening {
                            points: opening.points,
                            z: lo,
                            height: hi - lo,
                        });
                }
            }
            out.bodies.push(layer);
            out.stack.push(MechanicalStackLayer {
                id,
                z,
                thickness: spec.thickness,
            });
        }

        // Single-layer automatic ports are clipped directly here; ports straddling
        // two or more layers are split across all straddled layers in Stage 3.
        for port in ctx.auto_openings {
            let opening = &port.opening;
            let mut overlapping: Vec<(usize, f64, f64)> = out
                .bodies
                .iter()
                .enumerate()
                .filter_map(|(i, body)| {
                    if !matches!(
                        body.body.role,
                        Some(BodyRole::BottomCase | BodyRole::TopCase | BodyRole::MidLayer)
                    ) {
                        return None;
                    }
                    let bz = body.body.z?;
                    let lo = opening.z.max(bz);
                    let hi = (opening.z + opening.height).min(bz + body.body.thickness);
                    (hi > lo).then_some((i, lo, hi))
                })
                .collect();
            if overlapping.len() == 1 {
                let (idx, lo, hi) = overlapping.remove(0);
                let list = out.bodies[idx].body.openings.get_or_insert_with(Vec::new);
                let pos = list.len();
                list.push(CaseOpening {
                    points: opening.points.clone(),
                    z: lo,
                    height: hi - lo,
                });
                out.bodies[idx]
                    .body
                    .feature_semantics
                    .insert(format!("opening:{pos}"), FeatureSemantic::PortCutout);
            }
        }

        let pcb_thickness = (ctx.datums.pcb_top - ctx.datums.pcb_bottom).max(0.0);
        if pcb_thickness > 0.0 {
            out.stack.push(MechanicalStackLayer {
                id: "pcb".into(),
                z: ctx.datums.pcb_bottom,
                thickness: pcb_thickness,
            });
        }

        let pass_through: Vec<_> = out.bodies.iter().map(|body| body.body.id.clone()).collect();
        for bolt in &bolts {
            let bolt_radius = (bolt.hole_diameter + config.clearance).max(0.0) * 0.5;
            let intersects_pcb = circle_intersects_contours(bolt.at, bolt_radius, ctx.contours);
            let mut joint = closure_joint(
                bolt,
                ctx.datums,
                config.clearance,
                "",
                pass_through.clone(),
                intersects_pcb,
            );
            joint.kind = JointKind::SandwichThroughBolt;
            joint.z_from = low;
            joint.z_to = high;
            joint.boss_diameter = None;
            out.joints.push(joint);
        }
        apply_opening_allowance(ctx, &mut out);
        if let Some(adjusted) = &out.plate_contours {
            for body in out
                .bodies
                .iter_mut()
                .filter(|body| body.body.role == Some(BodyRole::Plate))
            {
                body.contours.clone_from(adjusted);
            }
        }
        out
    }
}

fn circle_intersects_contours(center: Vec2, radius: f64, contours: &[Contour]) -> bool {
    let radius_sq = radius * radius;
    contours.iter().filter(|c| !c.hole).any(|contour| {
        if contour.points.len() < 3 {
            return false;
        }
        if point_in_polygon(center, &contour.points) {
            return true;
        }
        contour.points.iter().enumerate().any(|(i, &a)| {
            let b = contour.points[(i + 1) % contour.points.len()];
            point_segment_distance_sq(center, a, b) <= radius_sq
        })
    })
}

fn point_in_polygon(point: Vec2, polygon: &[Vec2]) -> bool {
    let mut inside = false;
    let mut prev = polygon[polygon.len() - 1];
    for &curr in polygon {
        let intersects = ((curr.y > point.y) != (prev.y > point.y))
            && (point.x < (prev.x - curr.x) * (point.y - curr.y) / (prev.y - curr.y) + curr.x);
        if intersects {
            inside = !inside;
        }
        prev = curr;
    }
    inside
}

fn point_segment_distance_sq(point: Vec2, a: Vec2, b: Vec2) -> f64 {
    let abx = b.x - a.x;
    let aby = b.y - a.y;
    let len_sq = abx * abx + aby * aby;
    if len_sq <= 1e-12 {
        let dx = point.x - a.x;
        let dy = point.y - a.y;
        return dx * dx + dy * dy;
    }
    let t = (((point.x - a.x) * abx + (point.y - a.y) * aby) / len_sq).clamp(0.0, 1.0);
    let px = a.x + t * abx;
    let py = a.y + t * aby;
    let dx = point.x - px;
    let dy = point.y - py;
    dx * dx + dy * dy
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanical::compilers::two_piece::tests::{compile, document};
    use crate::mechanical::resolve;
    use crate::test_support::rectangle;

    fn layer(id: &str, kind: StackLayerKind, thickness: f64, inset: Option<f64>) -> StackLayerSpec {
        StackLayerSpec {
            id: id.into(),
            name: id.into(),
            kind,
            thickness,
            inset,
        }
    }

    #[test]
    fn five_layer_sandwich_anchors_to_switch_plate_and_drills_every_layer() {
        let layers = vec![
            layer("base", StackLayerKind::ClosedPlate, 2.0, None),
            layer("diffuser", StackLayerKind::Diffuser, 1.0, Some(3.0)),
            layer("spacer", StackLayerKind::OpenMidFrame, 5.0, None),
            layer("switches", StackLayerKind::SwitchPlate, 1.5, None),
            layer("bezel", StackLayerKind::OpenMidFrame, 2.0, Some(3.0)),
        ];
        let doc = document(EnclosureArchitecture::Sandwich {
            layers: layers.clone(),
        });
        let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let compiled = compile(&doc, &pcb, SandwichCompiler { layers });
        let expected = [
            ("bottom", BodyRole::BottomCase, -4.5, 2.0),
            ("layer:diffuser", BodyRole::MidLayer, -2.5, 1.0),
            ("layer:spacer", BodyRole::MidLayer, -1.5, 5.0),
            ("plate", BodyRole::Plate, 3.5, 1.5),
            ("layer:bezel", BodyRole::TopCase, 5.0, 2.0),
        ];
        assert_eq!(compiled.joints.len(), 1);
        let bolt = &compiled.joints[0];
        assert_eq!(bolt.kind, JointKind::SandwichThroughBolt);
        assert_eq!((bolt.z_from, bolt.z_to), (-4.5, 7.0));
        assert_eq!(bolt.pass_through_body_ids, expected.map(|(id, _, _, _)| id));
        assert!(bolt.needs_pcb_hole);

        let assembly = resolve(&doc, &pcb);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        assert!(crate::case::prepare(&assembly.case).is_ok());
        assert!(assembly.stack.iter().any(|layer| layer.id == "pcb"));
        assert_eq!(assembly.stack.len(), expected.len() + 1);
        assert_eq!(assembly.case.bodies.len(), expected.len());
        for ((body, layer), (id, role, z, thickness)) in assembly
            .case
            .bodies
            .iter()
            .zip(assembly.stack.iter().filter(|layer| layer.id != "pcb"))
            .zip(expected)
        {
            assert_eq!((&*layer.id, layer.z, layer.thickness), (id, z, thickness));
            assert_eq!(
                (
                    &*body.body.id,
                    body.body.role,
                    body.body.z,
                    body.body.thickness
                ),
                (id, Some(role), Some(z), thickness)
            );
            assert!(
                body.body
                    .mounts
                    .iter()
                    .flatten()
                    .any(|mount| mount.id == bolt.id && mount.kind == MountKind::Hole)
            );
        }
    }

    #[test]
    fn sandwich_default_preset_clears_pcb_and_sockets_and_skips_outboard_pcb_drills() {
        let layers = vec![
            layer("base", StackLayerKind::ClosedPlate, 3.0, None),
            layer("mid", StackLayerKind::OpenMidFrame, 8.1, None),
            layer("plate", StackLayerKind::SwitchPlate, 1.5, None),
            layer("bezel", StackLayerKind::OpenMidFrame, 3.0, None),
        ];
        let mut doc = document(EnclosureArchitecture::Sandwich {
            layers: layers.clone(),
        });
        // Add an outboard bolt outside the 60x40 PCB (e.g., at x = -2.0, y = 20.0).
        doc.mechanical.as_mut().unwrap().closure_mounts = Some(vec![Mount {
            id: "outboard-bolt".into(),
            at: Vec2 { x: -2.0, y: 20.0 },
            kind: MountKind::Hole,
            hole_diameter: 2.0,
            boss_diameter: None,
            height: None,
        }]);
        let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let compiled = compile(&doc, &pcb, SandwichCompiler { layers });
        assert!(!compiled.generation_blocked, "{:?}", compiled.diagnostics);
        let bottom = compiled
            .bodies
            .iter()
            .find(|b| b.body.id == "bottom")
            .unwrap();
        let bottom_top = bottom.body.z.unwrap() + bottom.body.thickness;
        // Solid base top is at -4.60 mm, cleanly below -1.60 mm PCB and -4.10 mm sockets.
        assert!((bottom_top - (-4.6)).abs() < 1e-6);
        assert!(compiled.stack.iter().any(|l| l.id == "pcb"));
        assert_eq!(compiled.joints.len(), 1);
        assert!(
            !compiled.joints[0].needs_pcb_hole,
            "outboard sandwich bolt must not request a PCB drill"
        );
    }

    #[test]
    fn sandwich_blocks_solid_layer_colliding_with_pcb() {
        // Legacy buggy preset: 2.0 base + 4.0 mid + 1.5 plate -> base is -2.5..-0.5, colliding with -1.6..0.0 PCB.
        let layers = vec![
            layer("base", StackLayerKind::ClosedPlate, 2.0, None),
            layer("mid", StackLayerKind::OpenMidFrame, 4.0, None),
            layer("plate", StackLayerKind::SwitchPlate, 1.5, None),
        ];
        let doc = document(EnclosureArchitecture::Sandwich {
            layers: layers.clone(),
        });
        let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let compiled = compile(&doc, &pcb, SandwichCompiler { layers });
        assert!(compiled.generation_blocked);
        assert!(
            compiled
                .diagnostics
                .iter()
                .any(|d| d.id == "mechanical:sandwich-occupied-z" && d.severity == Severity::Error),
            "expected sandwich-occupied-z error, got {:?}",
            compiled.diagnostics
        );
    }

    #[test]
    fn sandwich_without_switch_plate_starts_at_bottom_and_invalid_thickness_is_blocked() {
        let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let layers = vec![
            layer("base", StackLayerKind::ClosedPlate, 2.0, None),
            layer("diffuser", StackLayerKind::Diffuser, 1.0, None),
        ];
        let mut doc = document(EnclosureArchitecture::Sandwich {
            layers: layers.clone(),
        });
        doc.mechanical.as_mut().unwrap().closure_mounts = None;
        let compiled = compile(&doc, &pcb, SandwichCompiler { layers });
        assert_eq!(compiled.stack[0].z, -4.1);
        assert_eq!(compiled.stack[1].z, compiled.stack[0].z + 2.0);
        assert!(!compiled.joints.is_empty());
        for layers in [
            vec![],
            vec![layer("base", StackLayerKind::ClosedPlate, 0.0, None)],
            vec![layer("base", StackLayerKind::ClosedPlate, f64::NAN, None)],
        ] {
            let compiled = compile(&doc, &pcb, SandwichCompiler { layers });
            assert!(compiled.generation_blocked);
            assert!(
                compiled
                    .diagnostics
                    .iter()
                    .any(|finding| finding.id == "mechanical:sandwich-layers"
                        && finding.severity == Severity::Error)
            );
        }
    }

    #[test]
    fn sandwich_cuts_manual_openings_and_single_layer_auto_ports() {
        let mut doc = document(EnclosureArchitecture::Sandwich {
            layers: vec![
                layer("bot", StackLayerKind::ClosedPlate, 2.0, None),
                layer("mid", StackLayerKind::OpenMidFrame, 7.5, Some(4.0)),
                layer("plate", StackLayerKind::SwitchPlate, 1.5, None),
            ],
        });
        let mut usb = crate::test_support::definition("usb", "connector", None);
        usb.port_interfaces.push(PortInterface {
            id: "usb-c".into(),
            label: "USB-C".into(),
            at: Vec2 { x: 0.0, y: 15.0 },
            out: Vec2 { x: 0.0, y: 1.0 },
            width: 9.0,
            z_bottom: 0.2,
            height: 2.0,
            corner_radius: 1.0,
            max_reach: None,
        });
        doc.definitions.push(usb);
        doc.parts
            .push(crate::test_support::part_at("mcu", "usb", 30.0, 20.0));
        doc.boards[0].part_ids.push("mcu".into());
        doc.mechanical.as_mut().unwrap().openings = Some(vec![MechanicalOpening {
            id: "manual-slot".into(),
            vertices: rectangle(10.0, -5.0, 20.0, 5.0)
                .points
                .into_iter()
                .enumerate()
                .map(|(i, point)| MechanicalOpeningVertex {
                    id: format!("v{i}"),
                    point,
                })
                .collect(),
            z: -1.0,
            height: 2.0,
            next_vertex_identity: 4,
        }]);
        let assembly = resolve(&doc, &[rectangle(0.0, 0.0, 60.0, 40.0)]);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        assert!(crate::case::prepare(&assembly.case).is_ok());
        let mid = assembly
            .case
            .bodies
            .iter()
            .find(|b| b.body.id == "layer:mid")
            .unwrap();
        let openings = mid.body.openings.as_deref().unwrap_or(&[]);
        assert!(
            openings.len() >= 2,
            "sandwich mid-layer must receive both manual opening and single-layer auto port: {openings:?}"
        );
    }
}
