//! Plate-to-case fastening for the two-piece mount architectures.
use super::shared::{CompileContext, CompiledEnclosure, PlateMount, difference, intersection};
use crate::mechanical::{
    clearance::overlaps_pcb,
    joints::{JointHardwareSpec, JointKind, JointSpec},
    placement, rules,
};
use crate::model::*;

pub(super) const M2_CLEARANCE: f64 = 2.2;
pub(super) const INSERT_SEAT_DEPTH: f64 = 3.5;
// Keep the exact receiver cylinder inside its polygonal bearing pad.
pub(super) const BLIND_BOSS_PAD_RATIO: f64 = 0.95;
const HEAD_CLEARANCE: f64 = 0.4;
const HEAD_HEIGHT: f64 = 1.5;
const HEAD_DIAMETER_FACTOR: f64 = 1.8;

pub(super) fn boss_diameter(config: &MechanicalConfiguration, mount: &Mount) -> f64 {
    mount
        .boss_diameter
        .unwrap_or(mount.hole_diameter + 2.0 * placement::radial_wall(config))
}

pub(super) fn outboard_mounts(
    ctx: &CompileContext<'_>,
    stock: &[Contour],
    exclude: &[Contour],
    prefix: &str,
    radius: f64,
    z_range: (f64, f64),
) -> Result<Vec<Mount>, String> {
    let material = difference(stock, exclude)?;
    let mut mounts = Vec::new();
    // Solve independently for each shell so a disconnected half is never skipped.
    for ring in stock.iter().filter(|ring| !ring.hole) {
        let region = std::slice::from_ref(ring);
        let material = intersection(&material, region)?;
        let search = placement::MountSearch {
            material: &material,
            pcb: None,
            keepouts: ctx.keepouts,
            clearance: ctx.config.clearance,
            rim_margin: ctx.config.clearance,
            upper_clearance: None,
        };
        let placed = search.mounts_in_z_range(
            M2_CLEARANCE,
            radius,
            placement::target_count(region),
            prefix,
            z_range,
        );
        for mut mount in placed {
            mount.id = format!("{prefix}{}", mounts.len() + 1);
            mounts.push(mount);
        }
    }
    Ok(mounts)
}

pub(super) fn receiver_hardware(
    config: &MechanicalConfiguration,
    body: &str,
    hole: f64,
    pass_thickness: f64,
    seat_depth: f64,
) -> (FeatureSemantic, JointHardwareSpec) {
    let insert = &rules::CLOSURE_INSERT_PRESETS[if hole <= 2.4 {
        0
    } else if hole <= 2.8 {
        2
    } else {
        5
    }];
    let thread = format!("M{} × {}", insert.thread_diameter, insert.pitch);
    let heat_set = seat_depth >= INSERT_SEAT_DEPTH
        && *rules::body_process_method(config, body) == PlateMethod::Printed
        && crate::mechanical::dfm::process_profile(config, body)
            != Some(ManufacturingProcessProfile::Jlc3dpSla);
    let (semantic, pilot_diameter) = if heat_set {
        (FeatureSemantic::HeatSetInsert, insert.insert_diameter)
    } else {
        (FeatureSemantic::TappedHole, insert.thread_diameter * 0.85)
    };
    (
        semantic,
        JointHardwareSpec {
            designation: format!("{thread} socket head screw"),
            thread,
            thread_diameter: insert.thread_diameter,
            pilot_diameter,
            seat_depth,
            head_diameter: hole * HEAD_DIAMETER_FACTOR,
            head_height: HEAD_HEIGHT,
            head_profile: ScrewHeadProfile::Flat,
            screw_length: (pass_thickness + seat_depth - 0.5).floor(),
            seat_lead: None,
            seat_entry_z: None,
            seat_semantic: None,
            insert_length: None,
            hardware_notes: None,
        },
    )
}

pub(super) fn default_plate_mount_diameter(
    config: &MechanicalConfiguration,
    mode: PlateMount,
    hole: f64,
) -> f64 {
    let nominal = hole + 2.0 * placement::radial_wall(config);
    if mode != PlateMount::Top {
        return nominal;
    }
    let (_, hardware) = receiver_hardware(config, "top-case", hole, 0.0, INSERT_SEAT_DEPTH);
    crate::mechanical::dfm::process_profile(config, "top-case")
        .and_then(|profile| {
            crate::mechanical::dfm::DfmRuleSet::for_profile(profile).boss_radial_wall
        })
        .map_or(nominal, |(wall, _)| {
            nominal.max((hardware.pilot_diameter + 2.0 * wall) / BLIND_BOSS_PAD_RATIO)
        })
}

pub(super) fn head_pocket_ceiling(plate_top: f64) -> f64 {
    plate_top + HEAD_HEIGHT + HEAD_CLEARANCE
}

pub(super) fn head_pocket_diameter(hole: f64) -> f64 {
    hole * HEAD_DIAMETER_FACTOR + 2.0 * HEAD_CLEARANCE
}

pub(super) fn can_receive_blind_screw(config: &MechanicalConfiguration, body: &str) -> bool {
    matches!(
        rules::body_process_method(config, body),
        PlateMethod::Printed | PlateMethod::Cnc
    )
}

pub(super) fn emit_plate_mount(
    ctx: &CompileContext<'_>,
    mode: PlateMount,
    mount: &Mount,
    stock_top: f64,
    pcb_relief: Option<f64>,
    (top_ops, out): (&mut Vec<BodyOp>, &mut CompiledEnclosure),
) {
    let d = ctx.datums;
    let config = ctx.config;
    let bottom = mode == PlateMount::Bottom;
    let (kind, receiver, entry, end, axis) = if bottom {
        (
            JointKind::BottomMountScrew,
            "bottom",
            d.plate_bottom,
            d.floor_z,
            -1.0,
        )
    } else {
        (
            JointKind::TopMountScrew,
            "top-case",
            d.plate_top,
            stock_top,
            1.0,
        )
    };
    let (_, hardware) = receiver_hardware(
        config,
        receiver,
        mount.hole_diameter,
        config.plate_thickness,
        INSERT_SEAT_DEPTH,
    );
    if bottom {
        top_ops.push(BodyOp::SubtractCylinder {
            id: format!("head-clearance:{}", mount.id),
            at: mount.at,
            radius: head_pocket_diameter(mount.hole_diameter) / 2.0,
            z_min: d.plate_top,
            z_max: head_pocket_ceiling(d.plate_top),
            semantic: Some(FeatureSemantic::Counterbore),
        });
    }
    out.joints.push(JointSpec {
        id: mount.id.clone(),
        kind,
        at: mount.at,
        axis: Vec3 {
            x: 0.0,
            y: 0.0,
            z: axis,
        },
        z_from: entry,
        z_to: end,
        hole_diameter: mount.hole_diameter,
        boss_diameter: pcb_relief.and(mount.boss_diameter),
        receiver_body_id: receiver.into(),
        pass_through_body_ids: vec!["plate".into()],
        needs_pcb_hole: pcb_relief.is_some(),
        pcb_keepout_diameter: pcb_relief,
        hardware: Some(hardware),
    });
}

pub(super) fn pcb_relief(
    ctx: &CompileContext<'_>,
    mode: PlateMount,
    mount: &Mount,
    authored: bool,
) -> Option<f64> {
    // Automatic sites are outboard. Only authored, PCB-overlapping towers need a drill.
    let diameter = boss_diameter(ctx.config, mount);
    (mode == PlateMount::Bottom && authored && overlaps_pcb(mount.at, diameter, ctx.contours))
        .then_some(diameter + 2.0 * ctx.config.clearance)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanical::compilers::two_piece::tests::{body, compile, document, fastener, spec};
    use crate::mechanical::resolve;
    use crate::test_support::{definition, part_at, rectangle};

    use crate::geometry2d::inside_outline;
    use crate::mechanical::{clearance::overlaps_pcb, joints::MIN_BLIND_ROOF_MM};

    fn automatic_document(architecture: EnclosureArchitecture) -> ProjectDoc {
        let mut doc = document(architecture);
        doc.mechanical.as_mut().unwrap().closure_mounts = None;
        doc
    }

    fn cylinder(ops: &[BodyOp], prefix: &str, at: Vec2) -> (f64, f64, f64) {
        ops.iter()
            .find_map(|op| match op {
                BodyOp::SubtractCylinder {
                    id,
                    at: center,
                    radius,
                    z_min,
                    z_max,
                    ..
                } if id.starts_with(prefix) && *center == at => Some((*radius, *z_min, *z_max)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing {prefix} at {at:?}"))
    }

    /// Suspension mounts drilled through the switch plate, rebuilt from its
    /// `hole:*` ops exactly as joint lowering derives pass-through mounts.
    fn plate_tabs(assembly: &MechanicalAssembly) -> Vec<Mount> {
        body(assembly, "plate")
            .body
            .ops
            .iter()
            .filter_map(|op| match op {
                BodyOp::SubtractCylinder { id, at, radius, .. } => {
                    id.strip_prefix("hole:").map(|mount_id| Mount {
                        id: mount_id.into(),
                        at: *at,
                        kind: MountKind::Hole,
                        hole_diameter: 2.0 * radius,
                        boss_diameter: None,
                        height: None,
                    })
                }
                _ => None,
            })
            .collect()
    }

    fn extrusion_covers(op: &BodyOp, point: Vec2, low: f64, high: f64) -> bool {
        let BodyOp::Extrude {
            outer,
            holes,
            z_min,
            z_max,
            ..
        } = op
        else {
            return false;
        };
        let contains = |ring: &ExactRing| {
            let points = ring
                .segments
                .iter()
                .map(|segment| match segment {
                    RingSegment::Line { end } => *end,
                    _ => panic!("Expected polygonal stock"),
                })
                .collect::<Vec<_>>();
            boardstudio_contracts::polygon_contains(&points, point)
        };
        (*z_min - low).abs() < 1e-9
            && (*z_max - high).abs() < 1e-9
            && contains(outer)
            && !holes.iter().any(contains)
    }

    fn assert_outboard_closures(assembly: &MechanicalAssembly, pcb: &[Contour]) {
        let bottom = body(assembly, "bottom");
        let top = body(assembly, "top-case");
        let seam = top.body.z.unwrap();
        let closures = bottom
            .body
            .ops
            .iter()
            .filter_map(|op| match op {
                BodyOp::SubtractCylinder {
                    id,
                    at,
                    radius,
                    z_min,
                    z_max,
                    ..
                } if id.starts_with("hole:mount-proposal-") => Some((*at, *radius, *z_min, *z_max)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(closures.len() >= 2, "{:?}", assembly.diagnostics);
        let stock_top =
            top.body.z.unwrap() + top.body.thickness + top.body.wall_height.unwrap_or(0.0);
        for (at, radius, z_min, z_max) in &closures {
            assert_eq!((*z_min, *z_max), (bottom.body.z.unwrap(), seam));
            assert!(!overlaps_pcb(*at, 2.0 * radius, pcb));
            let (_, entry, end) = cylinder(&top.body.ops, "seat:mount-proposal-", *at);
            assert_eq!(entry, seam);
            assert!(end > entry && stock_top - end >= MIN_BLIND_ROOF_MM);
            assert!(!top.body.ops.iter().any(|op| matches!(
                op, BodyOp::SubtractCylinder { id, at: center, .. } if *center == *at && id.starts_with("hole:")
            )));
            if let Some(plate) = assembly.case.bodies.iter().find(|b| b.body.id == "plate") {
                assert!(!overlaps_pcb(*at, 2.0 * radius, &plate.contours));
            }
        }
    }

    #[test]
    fn top_mount_raises_the_rim_to_cover_its_blind_receivers() {
        let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let doc = automatic_document(EnclosureArchitecture::TopMount { two_piece: spec() });
        let assembly = resolve(&doc, &pcb);
        assert!(
            assembly.diagnostics.iter().any(|finding| {
                finding.id == "mechanical:bezel-top-raised"
                    && finding.severity == Severity::Warning
                    && finding.message.contains("from 8.00 mm to 10.00 mm")
            }),
            "raising the requested bezel must be reported: {:?}",
            assembly.diagnostics
        );
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        assert_outboard_closures(&assembly, &pcb);

        let plate = body(&assembly, "plate");
        let top = body(&assembly, "top-case");
        let bottom = body(&assembly, "bottom");
        assert_eq!(plate.body.z.unwrap() + plate.body.thickness, 5.0);
        let tabs = &plate_tabs(&assembly);
        assert!(tabs.len() >= 2);
        assert!((5..55).any(|x| !inside_outline(
            Vec2 {
                x: f64::from(x),
                y: -1.0
            },
            &plate.contours
        )));
        for tab in tabs {
            assert!(inside_outline(tab.at, &plate.contours));
            assert!(!inside_outline(tab.at, &pcb));
            let (_, entry, end) = cylinder(&top.body.ops, "seat:plate-mount-", tab.at);
            assert_eq!((entry, end), (5.0, 8.5));
            // The fixture asks for an 8 mm bezel, but the blind receiver needs
            // seat depth plus roof above the plate top (5 + 3.5 + 1.5 = 10).
            // The rim rises to that height so no boss stock pokes out as a
            // post above the bezel.
            assert!(
                top.body
                    .ops
                    .iter()
                    .any(|op| extrusion_covers(op, tab.at, 5.0, 10.0)),
                "bezel stock must cover the receiver at {:?}",
                tab.at
            );
            assert!(
                top.body.ops.iter().all(|op| match op {
                    BodyOp::Extrude { z_max, .. }
                    | BodyOp::UnionCylinder { z_max, .. }
                    | BodyOp::UnionPrism { z_max, .. } => *z_max <= 10.0 + 1e-9,
                    _ => true,
                }),
                "no top-case stock may rise above the bezel top"
            );
            assert!(bottom.body.ops.iter().all(|op| match op {
                BodyOp::SubtractCylinder { at, .. } | BodyOp::UnionCylinder { at, .. } =>
                    *at != tab.at,
                BodyOp::Extrude { id, .. } => !id.starts_with("perimeter-land:"),
                _ => true,
            }));
        }
        assert!(assembly.pcb_mount_requirements.is_empty());
    }

    #[test]
    fn automatic_plate_mounts_keep_a_web_from_automatic_closures() {
        // Both automatic searches share the fastener band beyond the plate.
        // They used to settle a few millimetres apart on the same land, so a
        // plate tab carried its own screw right beside a closure screw.
        let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
        for architecture in [
            EnclosureArchitecture::TopMount { two_piece: spec() },
            EnclosureArchitecture::BottomMount { two_piece: spec() },
        ] {
            let doc = automatic_document(architecture);
            let config = doc.mechanical.as_ref().unwrap().clone();
            let assembly = resolve(&doc, &pcb);
            assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
            let tabs = &plate_tabs(&assembly);
            assert!(tabs.len() >= 2);
            assert!(assembly.suggested_mounts.len() >= 2);
            for tab in tabs {
                let plate_radius = boss_diameter(&config, tab) / 2.0;
                for closure in assembly
                    .suggested_mounts
                    .iter()
                    .map(|closure| &closure.mount)
                {
                    let closure_radius = boss_diameter(&config, closure) / 2.0;
                    let distance = crate::geometry2d::distance(tab.at, closure.at);
                    assert!(
                        distance >= plate_radius + closure_radius + 1.0 - 1e-6,
                        "plate mount {} at {:?} crowds closure {} at {:?} ({distance:.2} mm)",
                        tab.id,
                        tab.at,
                        closure.id,
                        closure.at
                    );
                }
            }
        }
    }

    #[test]
    fn bezel_overhang_keeps_boss_lands_local_instead_of_bridging_tabs() {
        // With an overhang, the window inset used to start from the cavity
        // already carrying fastener pads, so each pad inflated into a tab
        // reaching across the opening. The window now starts clean and each
        // land is reserved locally: within a boss disc's tangential slab, no
        // window vertex may protrude inboard past the disc.
        let mut switch = definition("switch", "switch", None);
        switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
        let mut doc = crate::test_support::switch_document(
            vec![
                part_at("a", "switch", 20.0, 32.0),
                part_at("b", "switch", 39.05, 32.0),
                part_at("c", "switch", 58.1, 32.0),
                part_at("d", "switch", 20.0, 12.0),
                part_at("e", "switch", 39.05, 12.0),
                part_at("f", "switch", 58.1, 12.0),
            ],
            vec![switch],
        );
        let mut two_piece = spec();
        two_piece.bezel_overhang = 4.0;
        doc.mechanical = document(EnclosureArchitecture::TopMount { two_piece }).mechanical;
        doc.mechanical.as_mut().unwrap().closure_mounts = None;
        let config = doc.mechanical.as_ref().unwrap().clone();
        let pcb = [rectangle(0.0, 0.0, 80.0, 44.0)];
        let assembly = resolve(&doc, &pcb);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let top = body(&assembly, "top-case");
        let tabs = &plate_tabs(&assembly);
        assert!(tabs.len() >= 2);
        assert!(assembly.suggested_mounts.len() >= 2);
        let centroid = Vec2 { x: 40.0, y: 22.0 };
        let holes: Vec<_> = top.contours.iter().filter(|ring| ring.hole).collect();
        assert!(!holes.is_empty());
        let mut scallops = 0;
        for mount in tabs.iter().chain(
            assembly
                .suggested_mounts
                .iter()
                .map(|closure| &closure.mount),
        ) {
            let radius = boss_diameter(&config, mount) / 2.0;
            let inward = Vec2 {
                x: centroid.x - mount.at.x,
                y: centroid.y - mount.at.y,
            };
            let length = (inward.x * inward.x + inward.y * inward.y).sqrt();
            let inward = Vec2 {
                x: inward.x / length,
                y: inward.y / length,
            };
            for ring in &holes {
                for point in &ring.points {
                    let rel = Vec2 {
                        x: point.x - mount.at.x,
                        y: point.y - mount.at.y,
                    };
                    let along = rel.x * inward.x + rel.y * inward.y;
                    let side = rel.x * inward.y - rel.y * inward.x;
                    if side.abs() <= radius
                        && along > radius - 0.5
                        && (rel.x * rel.x + rel.y * rel.y).sqrt() <= radius + 0.5
                    {
                        scallops += 1;
                    }
                    assert!(
                        side.abs() > radius
                            || along <= radius + 0.35
                            || (rel.x * rel.x + rel.y * rel.y).sqrt() > radius + 5.0,
                        "window vertex {point:?} protrudes {along:.2} mm inboard of {} \
                         (disc radius {radius:.2} mm)",
                        mount.id
                    );
                }
            }
        }
        assert!(scallops > 0, "expected local boss lands in the window edge");
    }

    #[test]
    fn an_excessive_bezel_overhang_is_clamped_with_a_notice_not_dropped() {
        let mut two_piece = spec();
        two_piece.bezel_overhang = 30.0;
        let doc = automatic_document(EnclosureArchitecture::TopMount { two_piece });
        let assembly = resolve(&doc, &[rectangle(0.0, 0.0, 60.0, 40.0)]);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        assert!(
            assembly.diagnostics.iter().any(|finding| {
                finding.id == "mechanical:bezel-overhang-reduced"
                    && finding
                        .message
                        .contains("Bezel overhang reduced from 30 mm")
            }),
            "{:?}",
            assembly.diagnostics
        );
        let top = body(&assembly, "top-case");
        assert!(top.contours.iter().any(|ring| ring.hole));
    }

    #[test]
    fn bottom_mount_uses_perimeter_lands_and_clears_every_head() {
        let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let doc = automatic_document(EnclosureArchitecture::BottomMount { two_piece: spec() });
        let assembly = resolve(&doc, &pcb);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        assert_outboard_closures(&assembly, &pcb);

        let plate = body(&assembly, "plate");
        let top = body(&assembly, "top-case");
        let bottom = body(&assembly, "bottom");
        assert_eq!(plate.body.z, Some(3.5));
        let tabs = &plate_tabs(&assembly);
        assert!(tabs.len() >= 2);
        let floor = bottom.body.z.unwrap() + bottom.body.thickness;
        for tab in tabs {
            assert!(inside_outline(tab.at, &plate.contours));
            assert!(!overlaps_pcb(tab.at, 6.4, &pcb));
            let (_, _, entry) = cylinder(&bottom.body.ops, "seat:plate-mount-", tab.at);
            assert_eq!(entry, 3.5);
            assert!(
                bottom
                    .body
                    .ops
                    .iter()
                    .any(|op| extrusion_covers(op, tab.at, floor, 3.5))
            );
            assert!(
                top.body
                    .ops
                    .iter()
                    .any(|op| extrusion_covers(op, tab.at, 5.0, 8.0))
            );
            let (radius, start, end) = cylinder(&top.body.ops, "head-clearance:", tab.at);
            assert_eq!(start, 5.0);
            assert!(end + 1e-9 >= 5.0 + 1.5 + 0.4 && end < 8.0);
            assert!(radius + 1e-9 >= tab.hole_diameter * 0.9 + 0.4);
        }
        assert!(assembly.pcb_mount_requirements.is_empty());
    }

    #[test]
    fn authored_inboard_bottom_tower_requests_a_pcb_relief_and_keepout() {
        let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let mut doc = automatic_document(EnclosureArchitecture::BottomMount { two_piece: spec() });
        let mount = fastener("inboard", 8.0, 20.0);
        doc.mechanical.as_mut().unwrap().mounts = vec![mount.clone()];
        let assembly = resolve(&doc, &pcb);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let [requirement] = &assembly.pcb_mount_requirements[..] else {
            panic!("{:?}", assembly.pcb_mount_requirements)
        };
        assert_eq!(requirement.id, mount.id);
        assert_eq!(requirement.at, mount.at);
        assert_eq!(requirement.drill_diameter, 5.4);
        assert_eq!(requirement.keepout_diameter, 5.4);
        let bottom = body(&assembly, "bottom");
        assert!(bottom.body.ops.iter().any(|op| matches!(
            op, BodyOp::UnionCylinder { at, radius, z_max, .. }
                if *at == mount.at && *radius == 2.5 && *z_max == 3.5
        )));
    }

    #[test]
    fn authored_closures_cannot_cross_the_pcb_and_switch_plate() {
        let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let doc = document(EnclosureArchitecture::TopMount { two_piece: spec() });
        let assembly = resolve(&doc, &pcb);
        assert!(assembly.generation_blocked);
        assert!(assembly.diagnostics.iter().any(|finding| {
            finding.id == "mechanical:closure-land" && finding.severity == Severity::Error
        }));
        assert!(assembly.pcb_mount_requirements.is_empty());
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
            crate::compilers::TopMountCompiler {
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
        let mut doc =
            automatic_document(EnclosureArchitecture::IntegratedPlate { two_piece: spec() });
        doc.boards[0].part_ids.push("sw1".into());
        doc.parts.push(part_at("sw1", "switch", 25.0, 20.0));
        doc.definitions.push(definition("switch", "switch", None));
        let config = doc.mechanical.as_mut().unwrap();
        config.mounts = vec![fastener("legacy-plate-mount", 8.0, 30.0)];
        config.stabilizers = Some(vec![MechanicalStabilizerOverride {
            part_id: "sw1".into(),
            kind: MechanicalStabilizerKind::PcbMount,
            units: 2.0,
            rotation: None,
            profile: None,
        }]);
        config.profiles.push(
            crate::mechanical::builtin_profile(
                "switch".into(),
                MechanicalBuiltinProfile::MxSwitch,
                3.5,
            )
            .unwrap(),
        );
        let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let assembly = resolve(&doc, &pcb);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        assert_outboard_closures(&assembly, &pcb);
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
        assert_eq!(top.body.role, BodyRole::TopCase);
        assert!(top.body.ops.iter().any(|op| matches!(op, BodyOp::Extrude { holes, z_min, z_max, .. } if holes.len() >= 3 && (*z_min, *z_max) == (3.5, 5.0))));
        assert!(top.body.ops.iter().any(|op| matches!(op, BodyOp::Extrude { holes, z_min, z_max, .. } if holes.len() == 1 && (*z_min, *z_max) == (5.0, 8.0))));
        assert!(top.body.z.unwrap() <= 3.5);
        let reliefs: Vec<_> = top
            .body
            .ops
            .iter()
            .filter_map(|op| match op {
                BodyOp::SubtractPrism {
                    z_min,
                    z_max,
                    semantic: Some(FeatureSemantic::ReliefSlot),
                    ..
                } => Some((*z_min, *z_max)),
                _ => None,
            })
            .collect();
        assert!(
            reliefs.len() >= 3,
            "Expected relief for the switch and both stabilizer housings"
        );
        assert!(
            reliefs
                .iter()
                .all(|(low, high)| *low < *high && *high <= 3.5)
        );
        assert!(top.body.ops.iter().all(|op| match op {
            BodyOp::SubtractCylinder { id, .. } => id.starts_with("seat:mount-proposal-"),
            _ => true,
        }));
        assert!(
            body(&assembly, "bottom")
                .body
                .ops
                .iter()
                .all(|op| match op {
                    BodyOp::UnionCylinder { .. } => false,
                    BodyOp::SubtractCylinder { id, .. } => id.starts_with("hole:mount-proposal-"),
                    _ => true,
                })
        );
        assert!(assembly.pcb_mount_requirements.is_empty());
    }
}
