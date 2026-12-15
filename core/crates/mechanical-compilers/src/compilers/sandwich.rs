//! Consecutive sandwich layers with a shared through-bolt pattern.
use super::shared::{
    ArchitectureCompiler, CompileContext, CompiledEnclosure, ShellSpec, apply_opening_allowance,
    bottom_shell, closure_joint, flat_body, flat_shell, push_built, push_issue, push_opening_ops,
};
use super::shared::{frame_profile, inset_windows, outer_rings, reserve_fastener_material};
use crate::mechanical::{dfm, joints::JointKind, placement};
use crate::model::*;
use boardstudio_core_mechanical_base::mechanical::battery_fit::validate_sandwich_stack;

pub(super) struct SandwichCompiler {
    pub(super) layers: Vec<StackLayerSpec>,
}

impl ArchitectureCompiler for SandwichCompiler {
    #[cfg(test)]
    fn name(&self) -> &'static str {
        "sandwich"
    }

    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure {
        if self.layers.is_empty()
            || self
                .layers
                .iter()
                .any(|layer| !layer.thickness.is_finite() || layer.thickness <= 0.0)
        {
            return blocked(
                "sandwich-layers",
                "A sandwich requires layers with finite positive thickness.",
            );
        }
        let anchor = self
            .layers
            .iter()
            .position(|layer| layer.kind == StackLayerKind::SwitchPlate);
        let mut occupied_bands = vec![(ctx.datums.pcb_bottom, ctx.datums.pcb_top)];
        for (_, volume) in ctx.component_volumes {
            if volume.z.is_finite() && volume.height.is_finite() && volume.height > 0.0 {
                occupied_bands.push((volume.z, volume.z + volume.height));
            }
        }
        // Wave 3G C1: keycap travel bands above the plate, so solid lids
        // intersecting keycap envelopes fail via the occupied-band check.
        occupied_bands.extend(sandwich_keycap_bands(ctx));
        let Ok(validation) = validate_sandwich_stack(&self.layers, ctx.datums, &occupied_bands)
        else {
            return blocked(
                "sandwich-elevations",
                "Sandwich layers must advance to distinct finite elevations.",
            );
        };
        let elevations = &validation.elevations;
        // Wave 2 (Lane C) unity check: the anchored stack elevations must match
        // the canonical datum path exactly; any drift means `battery_fit` and
        // `datums` diverged and the coordinator merge must reunite them.
        debug_assert_eq!(
            validation.elevations,
            crate::mechanical::datums::sandwich_stack_elevations(
                &self.layers,
                ctx.datums.bottom_z,
                ctx.datums.plate_bottom
            ),
            "Sandwich elevations drifted from the canonical datum path"
        );
        let mut out = CompiledEnclosure::default();
        emit_usb_headroom_assistance(ctx, &self.layers, &mut out);
        let low = elevations[0];
        let high = elevations[self.layers.len()];
        if validation.battery_below_bottom {
            let bottom_target = if self.layers[0].kind == StackLayerKind::ClosedPlate {
                "bottom".to_owned()
            } else {
                format!("layer:{}", self.layers[0].id)
            };
            push_issue(
                &mut out,
                "sandwich-battery-below-bottom",
                Severity::Error,
                &format!(
                    "Battery ({:.2}..{:.2} mm) extends below the sandwich bottom ({:.2} mm).",
                    ctx.datums.battery_z,
                    ctx.datums.battery_z + ctx.datums.battery_height,
                    low
                ),
                vec!["battery".into(), bottom_target],
            );
        }
        let outer = outer_rings(ctx.frame_contours);
        let config = ctx.config;
        let bolts: Vec<Mount> = match config.effective_closure_mounts() {
            Some(closures) => closures.into_iter().map(|closure| closure.mount).collect(),
            None => placement::closures(config, ctx.contours, &outer, ctx.keepouts, high - low),
        };
        emit_sandwich_auto_validation(ctx, &self.layers, elevations, &bolts, &mut out);
        // Manual/profile openings do not vary per layer; clip the same set
        // into every overlapping sandwich layer.
        let (manual_openings, _) = super::shared::enclosure_openings(ctx, false);

        for (index, spec) in self.layers.iter().enumerate() {
            let last = index == self.layers.len() - 1;
            let (id, role, inset): (String, BodyRole, Option<f64>) = match spec.kind {
                StackLayerKind::ClosedPlate if index == 0 => {
                    ("bottom".into(), BodyRole::BottomCase, None)
                }
                StackLayerKind::ClosedPlate | StackLayerKind::OpenMidFrame => {
                    let role = if last {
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
            if let Some(collision) = validation
                .collisions
                .iter()
                .find(|collision| collision.layer_index == index)
            {
                let (lo, hi) = collision.occupied_band;
                push_issue(
                    &mut out,
                    "sandwich-occupied-z",
                    Severity::Error,
                    &format!(
                        "Solid sandwich layer '{}' ({:.2}..{:.2} mm) overlaps an occupied PCB/component/battery band ({:.2}..{:.2} mm).",
                        spec.name, collision.layer_z_band.0, collision.layer_z_band.1, lo, hi
                    ),
                    vec![id.clone()],
                );
            }
            let contours = if role == BodyRole::Plate {
                ctx.plate_contours.to_vec()
            } else if let Some(inset) = inset {
                match framed_contours(&outer, inset, &id, &bolts, dfm::minimum_web(config)) {
                    Ok(contours) => contours,
                    Err((code, message)) => {
                        push_issue(&mut out, code, Severity::Error, &message, vec![id]);
                        return out;
                    }
                }
            } else {
                outer.clone()
            };
            let layer = match role {
                BodyRole::Plate => {
                    flat_body(ctx, &id, &spec.name, role, z, spec.thickness, contours)
                }
                // The base layer is a flat floor slab that still follows any
                // underside tilt.
                BodyRole::BottomCase => bottom_shell(
                    ctx,
                    ShellSpec {
                        id: &id,
                        name: &spec.name,
                        role,
                        z,
                        thickness: spec.thickness,
                        wall_height: 0.0,
                        wall_thickness: config.wall_thickness,
                        radius: None,
                        contours,
                    },
                    &mut out.diagnostics,
                ),
                _ => flat_shell(ctx, &id, &spec.name, role, z, spec.thickness, contours),
            }
            .map(|mut layer| {
                layer.body.explosion_group = match role {
                    BodyRole::TopCase => Some(ExplosionGroup::TopShell),
                    BodyRole::Plate => Some(ExplosionGroup::Plate),
                    BodyRole::BottomCase => Some(ExplosionGroup::BottomShell),
                    _ => None,
                };
                // Clip manual/profile openings into each overlapping sandwich layer (B2).
                push_opening_ops(&mut layer, &manual_openings, Some((z, z + spec.thickness)));
                layer
            });
            push_built(&mut out, &id, layer);
            out.stack.push(MechanicalStackLayer {
                id,
                z,
                thickness: spec.thickness,
            });
        }

        // Automatic ports are fitted, snapped, and split across the layers
        // they straddle in Stage 3.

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
            let diameter = (bolt.hole_diameter + 2.0 * config.clearance).max(0.0);
            let intersects =
                crate::mechanical::clearance::overlaps_pcb(bolt.at, diameter, ctx.contours);
            let mut joint = closure_joint(
                bolt,
                ctx.datums,
                config.clearance,
                "",
                pass_through.clone(),
                intersects,
            );
            joint.kind = JointKind::SandwichThroughBolt;
            joint.z_from = low;
            joint.z_to = high;
            joint.boss_diameter = None;
            out.joints.push(joint);
        }
        // `apply_allowance` already re-lowers every Plate-role body, so
        // there is no second re-extrude pass here.
        apply_opening_allowance(ctx, &mut out);
        out
    }
}

/// Wave 2 (Lane C) USB fit assistance: when a resolved port corridor needs
/// more headroom than the current Sandwich top provides, name both explicit
/// choices with exact numbers instead of silently clipping the connector.
fn emit_usb_headroom_assistance(
    ctx: &CompileContext<'_>,
    layers: &[StackLayerSpec],
    out: &mut CompiledEnclosure,
) {
    use crate::mechanical::datums::{
        SANDWICH_USB_MIN_ROOF_MM, SandwichUsbResolution, sandwich_resolve_usb,
        sandwich_upper_geometry,
    };
    let Some(upper) = sandwich_upper_geometry(layers, ctx.datums) else {
        return;
    };
    for port in ctx.auto_openings {
        // USB-specific guidance only for cable-enabled ports; TRRS, switches
        // and custom non-USB openings keep legacy receptacle-only geometry.
        if port.cable.is_none() {
            continue;
        }
        let usb_bottom = port.opening.z;
        let usb_top = port.opening.z + port.opening.height;
        if !usb_bottom.is_finite() || !usb_top.is_finite() || usb_top <= usb_bottom {
            continue;
        }
        let Some(SandwichUsbResolution::RaiseTopCase {
            required_top_z,
            raised_upper_thickness_mm,
            notch_feasible,
            ..
        }) = sandwich_resolve_usb(
            layers,
            ctx.datums,
            usb_bottom,
            usb_top,
            SANDWICH_USB_MIN_ROOF_MM,
        )
        else {
            continue;
        };
        let upper_id = &layers[upper.layer_index].id;
        let alternative = if notch_feasible {
            ", or open the port as a top-edge notch to keep the lower profile"
        } else {
            "; the corridor clears the bezel stock, so a top-edge notch cannot release it"
        };
        push_issue(
            out,
            "sandwich-usb-headroom",
            Severity::Warning,
            &format!(
                "USB corridor '{}' reaches {usb_top:.2} mm, above the Sandwich top ({:.2} mm). Raise the '{upper_id}' layer to {raised_upper_thickness_mm:.2} mm (top {required_top_z:.2} mm) for an enclosed roof{alternative}.",
                port.part_id, upper.top_z,
            ),
            vec![format!("layer:{upper_id}"), port.part_id.clone()],
        );
    }
}

/// Keycap travel Z bands above the plate for parts with keycaps on the
/// compiled board (6 mm Choc, 12 mm full-height). Solid Sandwich layers
/// intersecting these fail via `validate_sandwich_stack` occupied bands.
fn sandwich_keycap_bands(ctx: &CompileContext<'_>) -> Vec<(f64, f64)> {
    use crate::mechanical::profiles::effective_family;
    let Some(board) = ctx
        .document
        .boards
        .iter()
        .find(|board| board.id == ctx.config.board_id)
    else {
        return Vec::new();
    };
    let plate_top = ctx.datums.plate_top;
    if !plate_top.is_finite() {
        return Vec::new();
    }
    let mut bands = Vec::new();
    for part in ctx
        .document
        .parts
        .iter()
        .filter(|part| board.part_ids.contains(&part.id))
    {
        let definition = ctx
            .document
            .definitions
            .iter()
            .find(|definition| definition.id == part.definition_id);
        let Some(keycap) = part.keycap.or(definition.and_then(|d| d.keycap)) else {
            continue;
        };
        if ![keycap.x, keycap.y]
            .iter()
            .all(|v| v.is_finite() && *v > 0.0)
        {
            continue;
        }
        let choc = definition.is_some_and(|definition| {
            matches!(
                effective_family(ctx.config, part, definition),
                Some(MechanicalSwitchFamily::ChocV1 | MechanicalSwitchFamily::ChocV2)
            )
        });
        let clearance = if choc { 6.0 } else { 12.0 };
        bands.push((plate_top, plate_top + clearance));
    }
    bands
}

/// Wave 3G C1 auto-validation: through-bolt length against stock fasteners
/// (error) and closed lids above the plate blocking switch access (warning).
fn emit_sandwich_auto_validation(
    ctx: &CompileContext<'_>,
    layers: &[StackLayerSpec],
    elevations: &[f64],
    bolts: &[Mount],
    out: &mut CompiledEnclosure,
) {
    use crate::mechanical::datums::{
        SANDWICH_MAX_THROUGH_BOLT_MM, sandwich_bolt_span_mm, sandwich_validate_bolt_length,
    };
    if !bolts.is_empty()
        && let Some(span) = sandwich_bolt_span_mm(layers, ctx.datums)
        && let Err(message) = sandwich_validate_bolt_length(span, SANDWICH_MAX_THROUGH_BOLT_MM)
    {
        push_issue(
            out,
            "sandwich-bolt-length",
            Severity::Error,
            &message,
            vec!["bottom".into()],
        );
    }
    let plate_top = ctx.datums.plate_top;
    if plate_top.is_finite() {
        let anchor = layers
            .iter()
            .position(|l| l.kind == StackLayerKind::SwitchPlate);
        for (index, layer) in layers.iter().enumerate() {
            let base = elevations.get(index).copied().unwrap_or(f64::NAN);
            // Closed plates above the switch plate cover the switches: flag
            // switch access (keycap travel bands already block Z collisions).
            if layer.kind == StackLayerKind::ClosedPlate
                && base.is_finite()
                && base >= plate_top - 1e-6
                && Some(index) != anchor
            {
                push_issue(
                    out,
                    "sandwich-switch-access",
                    Severity::Warning,
                    &format!(
                        "Closed Sandwich layer '{}' sits above the switch plate ({base:.2} mm); switches under it cannot be accessed without removing the lid.",
                        layer.name,
                    ),
                    vec![format!("layer:{}", layer.id)],
                );
            }
        }
    }
}

fn blocked(id: &str, message: &str) -> CompiledEnclosure {
    let mut out = CompiledEnclosure::default();
    push_issue(&mut out, id, Severity::Error, message, vec![]);
    out
}

fn framed_contours(
    outer: &[Contour],
    inset: f64,
    id: &str,
    bolts: &[Mount],
    min_web: f64,
) -> Result<Vec<Contour>, (&'static str, String)> {
    if inset <= 0.0 || !inset.is_finite() {
        return Err((
            "sandwich-inset",
            "A sandwich frame requires a finite positive wall inset.".into(),
        ));
    }
    let mut windows = inset_windows(outer, inset, id).map_err(|m| ("sandwich-inset", m))?;
    for bolt in bolts {
        reserve_fastener_material(&mut windows, bolt, min_web)
            .map_err(|m| ("sandwich-profile", m))?;
    }
    Ok(frame_profile(outer, &windows))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanical::compilers::two_piece::tests::{compile, document};
    use crate::mechanical::resolve;
    use crate::test_support::{BodyDetails, body_openings, prepare_body, rectangle};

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
                (id, role, Some(z), thickness)
            );
            assert!(
                BodyDetails::new(&prepare_body(body))
                    .regions
                    .iter()
                    .flat_map(|region| &region.mounts)
                    .any(|mount| mount.id == bolt.id
                        && mount.bore.is_some()
                        && mount.boss.is_none())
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
        doc.mechanical.as_mut().unwrap().closure_mounts = Some(vec![ClosureMount::new(
            ClosureMountKind::Screw,
            Mount {
                id: "outboard-bolt".into(),
                at: Vec2 { x: -2.0, y: 20.0 },
                kind: MountKind::Hole,
                hole_diameter: 2.0,
                boss_diameter: None,
                height: None,
            },
        )]);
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
            cable_access: None,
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
        let openings = body_openings(mid);
        assert!(
            openings.len() >= 2,
            "sandwich mid-layer must receive both manual opening and single-layer auto port: {openings:?}"
        );
    }

    #[test]
    fn sandwich_reports_battery_below_bottom_and_lowered_lid_collision() {
        let pcb = [rectangle(0.0, 0.0, 100.0, 70.0)];
        let mut cell = crate::test_support::battery();
        cell.at = Vec2 { x: 50.0, y: 35.0 };
        cell.cable_exit = cell.at;
        cell.size.z = 5.0;

        // 1. SwitchPlate-anchored Sandwich with battery below bottom emits sandwich-battery-below-bottom.
        let mut doc1 = document(EnclosureArchitecture::Sandwich {
            layers: crate::test_support::framed_sandwich_layers(),
        });
        let mut deep_cell = cell.clone();
        deep_cell.size.z = 8.0;
        doc1.mechanical.as_mut().unwrap().battery = Some(deep_cell);
        let a1 = resolve(&doc1, &pcb);
        assert!(a1.generation_blocked);
        assert!(
            a1.diagnostics.iter().any(|d| {
                d.id == "mechanical:sandwich-battery-below-bottom" && d.severity == Severity::Error
            }),
            "{:?}",
            a1.diagnostics
        );

        // 2. Bottom-anchored Sandwich with solid lid shifted into PCB emits sandwich-occupied-z.
        let mut doc2 = document(EnclosureArchitecture::Sandwich {
            layers: vec![
                layer("base", StackLayerKind::ClosedPlate, 2.0, None),
                layer("mid", StackLayerKind::OpenMidFrame, 4.5, None),
                layer("lid", StackLayerKind::ClosedPlate, 2.0, None),
            ],
        });
        doc2.mechanical.as_mut().unwrap().bottom_thickness = 2.0;
        doc2.mechanical.as_mut().unwrap().battery = Some(cell);
        let a2 = resolve(&doc2, &pcb);
        assert!(a2.generation_blocked);
        assert!(
            a2.diagnostics.iter().any(|d| {
                d.id == "mechanical:sandwich-occupied-z"
                    && d.severity == Severity::Error
                    && d.target_ids.iter().any(|t| t == "layer:lid")
            }),
            "{:?}",
            a2.diagnostics
        );
    }

    // Wave 2 (Lane C): USB fit assistance stays silent for enclosed corridors
    // and names the exact raise plus the notch alternative past the bezel top.
    #[test]
    fn sandwich_usb_headroom_warns_with_raise_and_notch_options() {
        use crate::mechanical::datums::{DatumSolveInput, EnclosureDatums};
        use crate::mechanical::keepouts::KeepoutMap;
        use crate::mechanical::ports::AutoPort;
        use crate::mechanical::types::expanded_outline;
        use crate::model::CableAccessSpec;

        let layers = vec![
            layer("base", StackLayerKind::ClosedPlate, 3.0, None),
            layer("mid", StackLayerKind::OpenMidFrame, 8.1, None),
            layer("plate", StackLayerKind::SwitchPlate, 1.5, None),
            layer("bezel", StackLayerKind::OpenMidFrame, 3.0, None),
        ];
        let doc = document(EnclosureArchitecture::Sandwich {
            layers: layers.clone(),
        });
        let config = doc.mechanical.as_ref().unwrap();
        let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let frame =
            expanded_outline(&pcb, config.wall_thickness + config.clearance, doc.revision).unwrap();
        let datums = EnclosureDatums::solve(DatumSolveInput {
            config,
            nominal_floor_z: -config.pcb_thickness,
            occupied_floor_z: -config.pcb_thickness,
            battery_top_z: -config.pcb_thickness,
            battery_height: config.battery_height(),
            wedge_gain_mm: 0.0,
            battery_sloped: false,
        });
        let keepouts = KeepoutMap::from_configuration(config);
        let run = |opening: CaseOpening| {
            // The taller non-cable port must never draw USB guidance.
            let auto = [
                AutoPort {
                    part_id: "decoy".into(),
                    max_reach: 18.0,
                    corner_radius: 0.0,
                    opening: CaseOpening {
                        z: 5.0,
                        height: 4.0,
                        ..opening.clone()
                    },
                    cable: None,
                },
                AutoPort {
                    part_id: "usb".into(),
                    max_reach: 18.0,
                    corner_radius: 0.0,
                    opening,
                    cable: Some(CableAccessSpec::usb_c_default()),
                },
            ];
            SandwichCompiler {
                layers: layers.clone(),
            }
            .compile(&CompileContext {
                document: &doc,
                config,
                contours: &pcb,
                plate_contours: &frame,
                frame_contours: &frame,
                plate_foam_contours: &pcb,
                bottom_foam_contours: &pcb,
                profile_openings: &[],
                auto_openings: &auto,
                component_volumes: &[],
                keepouts: &keepouts,
                datums: &datums,
                suspension_bosses: &[],
                battery_mount: None,
                prior_blocked: false,
                underside_tilt: None,
            })
        };
        let corridor = |z: f64, height: f64| CaseOpening {
            points: rectangle(28.0, 35.0, 32.0, 45.0).points,
            z,
            height,
        };
        // Fitting corridor (top 4.0 + 1.5 roof below the 8.0 bezel top).
        let fitting = run(corridor(0.0, 4.0));
        assert!(!fitting.generation_blocked, "{:?}", fitting.diagnostics);
        assert!(
            fitting
                .diagnostics
                .iter()
                .all(|finding| finding.id != "mechanical:sandwich-usb-headroom"),
            "{:?}",
            fitting.diagnostics
        );
        // Tall corridor (top 8.0) needs a 9.5 mm enclosed top: raise the bezel
        // to 4.5 mm, or keep the profile with a top-edge notch.
        let tall = run(corridor(4.0, 4.0));
        assert!(!tall.generation_blocked, "{:?}", tall.diagnostics);
        let mut warnings = tall
            .diagnostics
            .iter()
            .filter(|finding| finding.id == "mechanical:sandwich-usb-headroom");
        let warning = warnings.next().unwrap();
        assert!(warnings.next().is_none());
        assert!(warning.target_ids.iter().any(|id| id == "usb"));
        assert!(!warning.target_ids.iter().any(|id| id == "decoy"));
        assert_eq!(warning.severity, Severity::Warning);
        assert!(
            warning
                .message
                .contains("Raise the 'bezel' layer to 4.50 mm (top 9.50 mm)"),
            "{}",
            warning.message
        );
        assert!(
            warning.message.contains("top-edge notch"),
            "{}",
            warning.message
        );
    }

    // Wave 3G C1: auto-validation errors when the stack exceeds stock M2x30
    // bolts, warns when a closed lid covers switch access, and fails solid
    // lids that intersect keycap travel bands.
    #[test]
    fn sandwich_auto_validation_covers_bolt_switch_access_and_keycap_travel() {
        use crate::test_support::{definition, part_at};
        let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];

        // 1. A 37.5 mm stack exceeds the stock 30 mm through-bolt: error.
        let mut tall = crate::test_support::framed_sandwich_layers();
        tall[1].thickness = 30.0;
        let bolted = compile(
            &document(EnclosureArchitecture::Sandwich {
                layers: tall.clone(),
            }),
            &pcb,
            SandwichCompiler {
                layers: tall.clone(),
            },
        );
        assert!(bolted.generation_blocked, "{:?}", bolted.diagnostics);
        assert!(
            bolted.diagnostics.iter().any(|d| {
                d.id == "mechanical:sandwich-bolt-length" && d.severity == Severity::Error
            }),
            "{:?}",
            bolted.diagnostics
        );

        // Explicitly empty closure lists disable automatic through-bolts.
        let mut unbolted = document(EnclosureArchitecture::Sandwich {
            layers: tall.clone(),
        });
        unbolted.mechanical.as_mut().unwrap().closure_mounts = Some(vec![]);
        let unbolted = compile(&unbolted, &pcb, SandwichCompiler { layers: tall });
        assert!(unbolted.joints.is_empty());
        assert!(
            !unbolted
                .diagnostics
                .iter()
                .any(|d| d.id == "mechanical:sandwich-bolt-length")
        );

        // 2. A closed lid above the switch plate covers switch access: warning
        // only (no keycap parts, no Z collision with the PCB band).
        let mut lidded = crate::test_support::framed_sandwich_layers();
        lidded.push(layer("lid", StackLayerKind::ClosedPlate, 2.0, None));
        let covered = compile(
            &document(EnclosureArchitecture::Sandwich {
                layers: lidded.clone(),
            }),
            &pcb,
            SandwichCompiler { layers: lidded },
        );
        assert!(!covered.generation_blocked, "{:?}", covered.diagnostics);
        assert!(
            covered.diagnostics.iter().any(|d| {
                d.id == "mechanical:sandwich-switch-access"
                    && d.severity == Severity::Warning
                    && d.target_ids.iter().any(|t| t == "layer:lid")
            }),
            "{:?}",
            covered.diagnostics
        );

        // 3. The same lid intersects the 12 mm keycap travel band above the
        // plate once a keycapped switch is placed: occupied-layer error.
        let mut keyed = crate::test_support::framed_sandwich_layers();
        keyed.push(layer("lid", StackLayerKind::ClosedPlate, 2.0, None));
        let mut doc = document(EnclosureArchitecture::Sandwich {
            layers: keyed.clone(),
        });
        let mut switch = part_at("sw", "sw-def", 30.0, 20.0);
        switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
        doc.boards[0].part_ids.push(switch.id.clone());
        doc.parts.push(switch);
        doc.definitions.push(definition("sw-def", "switch", None));
        let blocked = compile(&doc, &pcb, SandwichCompiler { layers: keyed });
        assert!(blocked.generation_blocked, "{:?}", blocked.diagnostics);
        assert!(
            blocked.diagnostics.iter().any(|d| {
                d.id == "mechanical:sandwich-occupied-z"
                    && d.severity == Severity::Error
                    && d.target_ids.iter().any(|t| t == "layer:lid")
            }),
            "{:?}",
            blocked.diagnostics
        );
    }
}
