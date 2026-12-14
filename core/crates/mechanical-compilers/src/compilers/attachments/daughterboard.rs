use super::{
    FASTENER_CORNERS, FASTENER_HOLE_DIAMETER, FrameGeometry, body_index_by_role, finite_offset,
    positive_finite,
};
use crate::compilers::shared::{CompileContext, CompiledEnclosure, push_issue};
use crate::geometry2d::inside_outline;
use crate::mechanical::joints::{JointKind, JointSpec};
use crate::mechanical::ports::{
    AutoPort, THROUGH_WALL as PORT_THROUGH_WALL, access as port_access,
    daughterboard_port_interface,
};
use crate::model::{
    BodyRole, CaseOpening, DaughterboardPreset, DaughterboardSpec, EnclosureArchitecture,
    GasketCarrier, Severity, Vec2, Vec3,
};

const DB_STANDOFF_BOSS_DIAMETER: f64 = 5.0;
const DB_UNIFIED_HOLE_SPACING_X: f64 = 24.0;
const DB_UNIFIED_HOLE_SPACING_Y: f64 = 12.0;
const DB_CUSTOM_CORNER_INSET: f64 = 3.0;

pub(super) fn compile_daughterboard(
    ctx: &CompileContext<'_>,
    out: &mut CompiledEnclosure,
    frame: &FrameGeometry,
) {
    let Some(spec) = ctx.config.attachments.daughterboard.as_ref() else {
        return;
    };
    if ![spec.width, spec.depth, spec.thickness]
        .iter()
        .all(|v| positive_finite(*v))
        || !finite_offset(spec.offset)
    {
        super::warn_invalid_spec(out, "daughterboard-invalid", "Daughterboard bay", &spec.id);
        return;
    }
    let bay_center = Vec2 {
        x: frame.centroid.x + spec.offset.x,
        y: frame.centroid.y + spec.offset.y,
    };
    let bay_floor_z = ctx.datums.floor_z;
    // Daughterboard standoffs rise from `bay_floor_z` into the empty cavity above;
    // do not subtract a cavity-height pocket across the same Z span, which would
    // delete the standoffs on legacy bodies (H1).
    let bottom = body_index_by_role(&out.bodies, BodyRole::BottomCase);
    let receiver = bottom
        .map(|index| out.bodies[index].body.id.clone())
        .unwrap_or_default();
    // Unified bays share the standard 24 x 12 mm hole spacing clamped inside
    // the bay; custom bays inset 3 mm from each corner.
    let (spacing_x, spacing_y) = match spec.preset {
        DaughterboardPreset::UnifiedC3
        | DaughterboardPreset::UnifiedS1
        | DaughterboardPreset::UnifiedC5 => (
            DB_UNIFIED_HOLE_SPACING_X.min(spec.width),
            DB_UNIFIED_HOLE_SPACING_Y.min(spec.depth),
        ),
        DaughterboardPreset::Custom => (
            (spec.width - 2.0 * DB_CUSTOM_CORNER_INSET).max(0.0),
            (spec.depth - 2.0 * DB_CUSTOM_CORNER_INSET).max(0.0),
        ),
    };
    for (corner, (sx, sy)) in FASTENER_CORNERS.into_iter().enumerate() {
        let at = Vec2 {
            x: bay_center.x + sx * spacing_x / 2.0,
            y: bay_center.y + sy * spacing_y / 2.0,
        };
        // Standoffs outside the bottom shell would fail `case::prepare`.
        if let Some(bottom) = bottom
            && !inside_outline(at, &out.bodies[bottom].contours)
        {
            continue;
        }
        out.joints.push(JointSpec {
            id: format!("daughterboard-mount:{}:{corner}", spec.id),
            kind: JointKind::DaughterboardMount,
            at,
            axis: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
            z_from: bay_floor_z,
            z_to: bay_floor_z + spec.thickness,
            hole_diameter: FASTENER_HOLE_DIAMETER,
            boss_diameter: Some(DB_STANDOFF_BOSS_DIAMETER),
            receiver_body_id: receiver.clone(),
            pass_through_body_ids: Vec::new(),
            needs_pcb_hole: false,
            pcb_keepout_diameter: None,
            hardware: None,
        });
    }
    if let EnclosureArchitecture::Gasket {
        carrier: GasketCarrier::Pcb,
        ..
    } = &ctx.config.architecture
    {
        let (downward_travel, _, _) =
            crate::mechanical::datums::effective_gasket_travel(ctx.config);
        let ffc_clearance =
            (ctx.datums.pcb_bottom - downward_travel) - (bay_floor_z + spec.thickness);
        if ffc_clearance < 2.0 - 1e-6 {
            push_issue(
                out,
                "daughterboard-ffc-clearance",
                Severity::Warning,
                &format!(
                    "Floating-PCB daughterboard bay '{}' leaves only {ffc_clearance:.2} mm of vertical FFC/JST-SH routing clearance below max PCB travel (requires >= 2.00 mm).",
                    spec.id
                ),
                vec![format!("daughterboard:{}", spec.id)],
            );
        }
    }
    push_daughterboard_port(ctx, out, frame, spec, bay_floor_z);
}

/// Rear USB-C access corridor for a daughterboard bay, resolved against the
/// enclosure's rear wall and handed to Stage 3 through `out.extra_ports`.
fn push_daughterboard_port(
    ctx: &CompileContext<'_>,
    out: &mut CompiledEnclosure,
    frame: &FrameGeometry,
    spec: &DaughterboardSpec,
    bay_floor_z: f64,
) {
    let interface = daughterboard_port_interface(spec);
    // The interface anchor is bay-relative; the absolute anchor is the bay
    // center (`frame.centroid + spec.offset`) plus the rear-edge inset.
    let anchor = Vec2 {
        x: frame.centroid.x + interface.at.x,
        y: frame.centroid.y + interface.at.y,
    };
    let reach = frame.hi.y - anchor.y;
    if !reach.is_finite() || reach <= 0.0 {
        push_issue(
            out,
            "daughterboard-port-unreachable",
            Severity::Warning,
            &format!(
                "Daughterboard bay {} cannot reach the rear wall; its USB-C opening was skipped.",
                spec.id
            ),
            vec![],
        );
        return;
    }
    // Fixed-bay recess: a wall deeper than `max_recess_mm` cannot seat the
    // boot, so block like the board ports instead of cutting a dead corridor.
    if let Some(cable) = interface.cable_access
        && let Some(blocked) =
            port_access::check_recess(&format!("{}:usb-c", spec.id), reach, cable)
    {
        out.diagnostics.push(blocked);
        return;
    }
    let length = interface.out.x.hypot(interface.out.y);
    let outward = if length.is_finite() && length > 1e-9 {
        Vec2 {
            x: interface.out.x / length,
            y: interface.out.y / length,
        }
    } else {
        Vec2 { x: 0.0, y: 1.0 }
    };
    let lateral = Vec2 {
        x: -outward.y,
        y: outward.x,
    };
    // Fixed case mount: zero gasket travel even on gasket builds (the bay is
    // screwed to the floor, not riding the plate). One shared sweep with the
    // board ports: finished overmold, no duplicate pad, travel once (zero).
    let travel = crate::mechanical::datums::port_vertical_travel(ctx.config, true);
    debug_assert_eq!(travel, (0.0, 0.0, 0.0));
    let pad = port_access::fit_pad(ctx.config.clearance, travel);
    let (swept_width, bottom, top) = port_access::swept_aperture(
        interface.width,
        interface.z_bottom,
        interface.height,
        interface.cable_access,
        pad,
        travel,
        false,
        bay_floor_z + spec.thickness,
    );
    let offset = Vec2 {
        x: lateral.x * (swept_width / 2.0),
        y: lateral.y * (swept_width / 2.0),
    };
    let start = Vec2 {
        x: anchor.x - outward.x * PORT_THROUGH_WALL,
        y: anchor.y - outward.y * PORT_THROUGH_WALL,
    };
    let end = Vec2 {
        x: anchor.x + outward.x * (reach + PORT_THROUGH_WALL),
        y: anchor.y + outward.y * (reach + PORT_THROUGH_WALL),
    };
    out.extra_ports.push(AutoPort {
        part_id: format!("{}:usb-c", spec.id),
        max_reach: (reach + PORT_THROUGH_WALL + 4.0).max(18.0),
        // Cable corridors cut rectangular (plan B2); rounding pinches entry.
        corner_radius: 0.0,
        cable: interface.cable_access,
        opening: CaseOpening {
            points: vec![
                Vec2 {
                    x: start.x - offset.x,
                    y: start.y - offset.y,
                },
                Vec2 {
                    x: end.x - offset.x,
                    y: end.y - offset.y,
                },
                Vec2 {
                    x: end.x + offset.x,
                    y: end.y + offset.y,
                },
                Vec2 {
                    x: start.x + offset.x,
                    y: start.y + offset.y,
                },
            ],
            z: bottom,
            height: top - bottom,
        },
    });
}
