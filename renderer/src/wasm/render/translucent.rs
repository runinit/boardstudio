//! Classification, alpha resolution, material state sync, and back-to-front
//! painter ordering for the translucent assembly pass and two-half scenes.

use super::super::*;
use std::collections::HashMap;
use three_d::{Blend, DepthTest, MetricSpace, Srgba, Vec3, Vec4, WriteMask};

/// Semantic assembly tier for translucent vs opaque presentation.
///
/// Discriminants also define the bottom-to-top Z stack order within a half
/// (`BottomShell` below `Pcb`, `Pcb` below `Plate`/`InnerLayer`, `Plate`
/// below `SwitchOrKeycap`, and `TopShell` outermost above them).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(in crate::wasm) enum AssemblyClass {
    OpaqueHardware,
    BottomShell,
    Pcb,
    InnerLayer,
    Plate,
    SwitchOrKeycap,
    TopShell,
    LiveProxy,
}

impl AssemblyClass {
    pub(in crate::wasm) fn parse(role: &str) -> Option<Self> {
        match role {
            "shell" | "top-shell" | "top-case" | "weight" | "badge" | "side-panel" => {
                Some(Self::TopShell)
            }
            "bottom-shell" | "bottom-case" | "tray" => Some(Self::BottomShell),
            "plate" => Some(Self::Plate),
            "inner" | "foam" | "spacer" | "gasket" | "gasket-element" | "mid-layer" => {
                Some(Self::InnerLayer)
            }
            "pcb" => Some(Self::Pcb),
            "switch" | "keycap" => Some(Self::SwitchOrKeycap),
            "controller" | "connector" | "port" | "port-insert" | "hardware" | "opaque"
            | "encoder" | "passive" | "battery" | "handle" => Some(Self::OpaqueHardware),
            _ => None,
        }
    }

    /// Target opacity (`0..=255`) when translucent assembly mode is active.
    /// Controllers, connectors, ports, and handles stay fully opaque (`255`).
    pub(in crate::wasm) fn translucent_alpha(self) -> u8 {
        match self {
            Self::OpaqueHardware | Self::LiveProxy => 255,
            Self::BottomShell | Self::TopShell => 92,
            Self::InnerLayer | Self::Plate => 112,
            Self::SwitchOrKeycap => 108,
            Self::Pcb => 136,
        }
    }

    /// Vertical stack order within one keyboard half when viewed from `+Z`.
    fn stack_rank(self) -> i32 {
        match self {
            Self::OpaqueHardware => -1,
            Self::BottomShell => 0,
            Self::Pcb => 1,
            Self::InnerLayer => 2,
            Self::Plate => 3,
            Self::SwitchOrKeycap => 4,
            Self::TopShell => 5,
            Self::LiveProxy => 6,
        }
    }
}

/// Prefix an object identifier cleanly for a companion half (`"half:<half_id>:<id>"`).
pub(in crate::wasm) fn half_object_id(half_id: &str, id: &str) -> String {
    if id.starts_with("half:") {
        id.to_owned()
    } else {
        format!("half:{half_id}:{id}")
    }
}

/// Returns the companion half identifier from `"half:<half_id>:<id>"`.
pub(in crate::wasm) fn object_half_id(id: &str) -> Option<&str> {
    let rest = id.strip_prefix("half:")?;
    let (half_id, _) = rest.split_once(':')?;
    (!half_id.is_empty()).then_some(half_id)
}

/// Strip `"half:<half_id>:"` when classifying companion objects identically to primary objects.
pub(in crate::wasm) fn strip_half_prefix(id: &str) -> &str {
    let Some(rest) = id.strip_prefix("half:") else {
        return id;
    };
    rest.split_once(':').map_or(id, |(_, bare)| bare)
}

pub(in crate::wasm) fn is_companion_half_object(groups: &[String], id: &str) -> bool {
    object_half_id(id).is_some() || groups.iter().any(|group| group == "__companion_half__")
}

fn contains_any_ascii_ci(haystack: &str, needles: &[&str]) -> bool {
    let lower = haystack.to_ascii_lowercase();
    needles.iter().any(|needle| lower.contains(needle))
}

fn is_designator_prefix(text: &str, prefix: &str) -> bool {
    text.strip_prefix(prefix)
        .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
}

pub(in crate::wasm) fn classify_object(
    id: &str,
    groups: &[String],
    roles: &HashMap<String, AssemblyClass>,
) -> AssemblyClass {
    let bare = strip_half_prefix(id);
    if bare.starts_with("gasket-handle:") || groups.iter().any(|g| g == "GasketHandles") {
        return AssemblyClass::OpaqueHardware;
    }
    if bare.starts_with("live-proxy:") || groups.iter().any(|g| g == "LiveProxies") {
        return AssemblyClass::LiveProxy;
    }
    if let Some(&explicit) = roles.get(id).or_else(|| roles.get(bare)) {
        return explicit;
    }
    classify_by_metadata(bare, groups)
}

pub(in crate::wasm) fn classify_by_metadata(bare: &str, groups: &[String]) -> AssemblyClass {
    if bare.starts_with("port-insert:")
        || bare == "battery"
        || contains_any_ascii_ci(
            bare,
            &[
                "controller",
                "mcu",
                "nice_nano",
                "nice!nano",
                "supermini",
                "promicro",
                "pro-micro",
                "xiao",
                "rp2040",
                "connector",
                "usb",
                "trrs",
                "jst",
                "jack",
                "port",
                "encoder",
                "reset",
                "power",
            ],
        )
        || groups.iter().any(|g| {
            contains_any_ascii_ci(
                g,
                &[
                    "controller",
                    "mcu",
                    "nice_nano",
                    "nice!nano",
                    "supermini",
                    "promicro",
                    "pro-micro",
                    "xiao",
                    "rp2040",
                    "connector",
                    "usb",
                    "trrs",
                    "jst",
                    "jack",
                    "port",
                    "encoder",
                ],
            ) || is_designator_prefix(g, "U")
                || is_designator_prefix(g, "J")
                || is_designator_prefix(g, "MCU")
        })
        || is_designator_prefix(bare, "U")
        || is_designator_prefix(bare, "J")
        || is_designator_prefix(bare, "MCU")
    {
        return AssemblyClass::OpaqueHardware;
    }
    if super::super::scene::is_keycap_body_id(bare)
        || groups.iter().any(|g| g == "Keycaps")
        || contains_any_ascii_ci(bare, &["switch"])
        || groups
            .iter()
            .any(|g| contains_any_ascii_ci(g, &["switch"]) || is_designator_prefix(g, "SW"))
        || is_designator_prefix(bare, "SW")
    {
        return AssemblyClass::SwitchOrKeycap;
    }
    if bare == "pcb"
        || bare == "pcb-selection"
        || groups.iter().any(|g| g == "PCB")
        || is_print_layer(groups)
    {
        return AssemblyClass::Pcb;
    }
    match bare {
        "bottom-shell" | "tray" => AssemblyClass::BottomShell,
        "top-shell" | "weight" | "badge" => AssemblyClass::TopShell,
        _ if bare.starts_with("side-panel") => AssemblyClass::TopShell,
        "plate" => AssemblyClass::Plate,
        "spacer" | "mid-layer" | "plate-foam" | "bottom-foam" => AssemblyClass::InnerLayer,
        _ if bare.contains("foam") || bare.starts_with("gasket:") => AssemblyClass::InnerLayer,
        _ if groups.iter().any(|g| g == "Models") => AssemblyClass::OpaqueHardware,
        _ => AssemblyClass::TopShell,
    }
}

pub(in crate::wasm) fn apply_assembly_translucency(
    albedo: Srgba,
    class: AssemblyClass,
    translucent_active: bool,
) -> Srgba {
    if !translucent_active {
        return albedo;
    }
    let alpha = class.translucent_alpha();
    if alpha < 255 {
        Srgba::new(albedo.r, albedo.g, albedo.b, albedo.a.min(alpha))
    } else {
        albedo
    }
}

/// Synchronize `albedo` AND Three-d transparency state (`is_transparent`,
/// `write_mask`, `blend`) so toggling translucency dynamically switches
/// objects between opaque depth-writing and premultiplied blended passes.
pub(in crate::wasm) fn set_material_albedo(material: &mut SectionMaterial, albedo: Srgba) {
    material.physical.albedo = albedo;
    let transparent = albedo.a < 255;
    material.physical.is_transparent = transparent;
    material.physical.render_states.write_mask = if transparent {
        WriteMask::COLOR
    } else {
        WriteMask::COLOR_AND_DEPTH
    };
    material.physical.render_states.blend = if transparent {
        SOURCE_OVER_BLEND
    } else {
        Blend::Disabled
    };
}

pub(in crate::wasm) fn set_line_material_state(
    material: &mut SectionMaterial,
    emissive: Srgba,
    alpha: u8,
    depth_test: DepthTest,
    clip: Option<Vec4>,
) {
    material.section = clip;
    material.physical.render_states.depth_test = depth_test;
    material.physical.render_states.write_mask = WriteMask::COLOR;
    material.physical.albedo = Srgba::new(0, 0, 0, alpha);
    material.physical.emissive = emissive;
    let transparent = alpha < 255;
    material.physical.is_transparent = transparent;
    material.physical.render_states.blend = if transparent {
        SOURCE_OVER_BLEND
    } else {
        Blend::Disabled
    };
}

/// World-space AABB for a `RenderObject` including `base_transform`, `pose`, and `explode`.
pub(in crate::wasm) fn world_aabb(
    item: &RenderObject,
    view: &str,
    explode_amount: Option<f32>,
) -> Option<(Vec3, Vec3)> {
    let (local_min, local_max) = item.local_aabb?;
    let transform = Mat4::from_translation(Vec3::new(
        0.0,
        0.0,
        exploded_view_offset(view, item.explode, explode_amount),
    )) * item.world_transform();
    let corners = [
        Vec3::new(local_min.x, local_min.y, local_min.z),
        Vec3::new(local_max.x, local_min.y, local_min.z),
        Vec3::new(local_min.x, local_max.y, local_min.z),
        Vec3::new(local_max.x, local_max.y, local_min.z),
        Vec3::new(local_min.x, local_min.y, local_max.z),
        Vec3::new(local_max.x, local_min.y, local_max.z),
        Vec3::new(local_min.x, local_max.y, local_max.z),
        Vec3::new(local_max.x, local_max.y, local_max.z),
    ];
    let mut min = Vec3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
    let mut max = Vec3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
    for c in corners {
        let p = (transform * c.extend(1.0)).truncate();
        min = Vec3::new(min.x.min(p.x), min.y.min(p.y), min.z.min(p.z));
        max = Vec3::new(max.x.max(p.x), max.y.max(p.y), max.z.max(p.z));
    }
    Some((min, max))
}

fn xy_bounds_overlap(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> bool {
    a.0.x <= b.1.x && b.0.x <= a.1.x && a.0.y <= b.1.y && b.0.y <= a.1.y
}

/// Deterministic back-to-front draw order for translucent objects.
///
/// Separates laterally distinct objects/halves by camera view-axis distance,
/// while resolving concentric/vertically nested shell, plate, PCB, and switch
/// layers along the active viewing hemisphere (`+Z` vs `-Z`) so enclosing top
/// and bottom shells never invert against enclosed layers sharing AABB centers.
pub(in crate::wasm) fn cmp_translucent_order(
    camera_pos: Vec3,
    view_dir: Vec3,
    view: &str,
    explode_amount: Option<f32>,
    roles: &HashMap<String, AssemblyClass>,
    a: &RenderObject,
    b: &RenderObject,
) -> std::cmp::Ordering {
    let half_a = object_half_id(&a.id);
    let half_b = object_half_id(&b.id);
    let box_a = world_aabb(a, view, explode_amount);
    let box_b = world_aabb(b, view, explode_amount);
    let ca = box_a.map_or(Vec3::new(0.0, 0.0, 0.0), |(lo, hi)| (lo + hi) * 0.5);
    let cb = box_b.map_or(Vec3::new(0.0, 0.0, 0.0), |(lo, hi)| (lo + hi) * 0.5);

    if half_a == half_b
        && let (Some(ba), Some(bb)) = (box_a, box_b)
        && xy_bounds_overlap(ba, bb)
        && view_dir.z.abs() >= 0.15
    {
        let class_a = classify_object(&a.id, &a.groups, roles);
        let class_b = classify_object(&b.id, &b.groups, roles);
        let rank_a = class_a.stack_rank();
        let rank_b = class_b.stack_rank();
        if rank_a != rank_b {
            // `LiveProxy` draws after enclosed structural layers (depth-tested against opaque).
            if class_a == AssemblyClass::LiveProxy {
                return std::cmp::Ordering::Greater;
            }
            if class_b == AssemblyClass::LiveProxy {
                return std::cmp::Ordering::Less;
            }
            // Camera looking down from +Z (`view_dir.z < 0`): bottom draws first, top draws last.
            // Camera looking up from -Z (`view_dir.z > 0`): top draws first, bottom draws last.
            return if view_dir.z < 0.0 {
                rank_a.cmp(&rank_b)
            } else {
                rank_b.cmp(&rank_a)
            };
        }
    }

    let depth_a = (ca - camera_pos).dot(view_dir);
    let depth_b = (cb - camera_pos).dot(view_dir);
    // Larger forward depth = farther from camera = draw earlier.
    depth_b
        .total_cmp(&depth_a)
        .then_with(|| {
            camera_pos
                .distance2(cb)
                .total_cmp(&camera_pos.distance2(ca))
        })
        .then_with(|| a.scene_order.cmp(&b.scene_order))
}
