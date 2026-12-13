//! Live proxies for a [`PlacementDraft`](boardstudio_core_mechanical::mechanical::live_interference::placement_draft::PlacementDraft):
//! each evaluated item lowers to [`HardwareProxySpec`]s, and a proxy's mesh is
//! built only when its `(proxy_id, shape_key)` is not cached. Frames otherwise
//! carry the cached `Rc` mesh buffers plus a pose matrix, so the renderer
//! reuses the GPU upload. No CAD job, document clone, or debounce sits on the
//! path.

use crate::draft_mesh::{boss_cylinder_proxy, extruded_polygon_mesh, oriented_box_proxy};
use boardstudio_core_mechanical::mechanical::change::MountCollection as Collection;
use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
    GasketSolidGeometry, MagnetPocketGeometry, MagneticRailGeometry, PlacementEvaluation,
    PlacementGeometry, PlacementObstacle, PlacementObstacleKind, ScrewBoreGeometry,
    TadpolePinGeometry,
};
use boardstudio_core_mechanical::mechanical::live_interference::{
    BLOCKER_CLOSURE_SITE, BLOCKER_POCKET_FLOOR, BLOCKER_POCKET_ROOF, BLOCKER_RAIL_DISCS,
    BLOCKER_RAIL_LENGTH, BLOCKER_RAIL_RUN,
};
use boardstudio_model::model::{
    ExplosionGroup, MagneticRailProfile, MechanicalBattery, Pose2, Pose3, Vec2, Vec3,
};
use boardstudio_web_host::renderer_host::{
    HighlightSeverity, LiveHighlight, LivePreviewBuffers, LiveProxy, SceneMeshEntry,
};
use boardstudio_web_ui_shared::viewport_3d::battery_mesh::build_battery_mesh;
use boardstudio_web_ui_shared::viewport_3d::live_preview::{
    live_translation_matrix, push_live_pose, rigid_2d_delta_matrix,
};
use std::{borrow::Cow, collections::BTreeMap};

/// The renderer's battery pouch colour.
const BATTERY_POUCH_COLOR: [f32; 4] = [0.76, 0.43, 0.24, 1.0];

/// The single projected callout the viewport shows for the worst hit.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LiveCallout {
    pub text: String,
    pub at: Vec2,
    pub z: f64,
    pub red: bool,
}

/// Shared blocked-obstacle phrasing for the inspector, drag, and live guidance.
pub(crate) fn format_blocked_obstacle(
    kind: PlacementObstacleKind,
    blocker_id: &str,
    label: Option<&str>,
    deficit_mm: f64,
) -> String {
    let depth = deficit_mm.abs();
    match (kind, blocker_id) {
        (PlacementObstacleKind::CaseExterior, _) => {
            format!("Outside case exterior by {depth:.1} mm")
        }
        (PlacementObstacleKind::MagneticFit, BLOCKER_RAIL_LENGTH) => {
            format!("Short of minimum rail length by {depth:.1} mm")
        }
        (PlacementObstacleKind::MagneticFit, BLOCKER_RAIL_RUN) => {
            "Extends past straight perimeter run".to_owned()
        }
        (PlacementObstacleKind::MagneticFit, BLOCKER_POCKET_FLOOR) => {
            format!("Breaks through pocket floor by {depth:.1} mm")
        }
        (PlacementObstacleKind::MagneticFit, BLOCKER_POCKET_ROOF) => {
            format!("Breaks through pocket roof by {depth:.1} mm")
        }
        (PlacementObstacleKind::MagneticFit, BLOCKER_RAIL_DISCS) => {
            "Too short for magnetic disc spacing".to_owned()
        }
        (PlacementObstacleKind::MagneticFit, _) => match label {
            Some(label) => format!("Fails {label}"),
            None => "Fails magnetic closure fit".to_owned(),
        },
        (PlacementObstacleKind::CaseWall, BLOCKER_CLOSURE_SITE) => {
            format!("Off closure site by {depth:.1} mm")
        }
        _ => match label {
            Some(label) => format!("Overlaps {label} by {depth:.1} mm"),
            None => format!("Overlaps by {depth:.1} mm"),
        },
    }
}

pub(crate) fn gasket_proxy_id(support_id: &str) -> String {
    format!("live-proxy:gasket:{support_id}")
}

pub(crate) fn gasket_upper_proxy_id(support_id: &str) -> String {
    format!("live-proxy:gasket:{support_id}:upper")
}

pub(crate) fn gasket_stem_proxy_id(support_id: &str) -> String {
    format!("live-proxy:gasket:{support_id}:stem")
}

pub(crate) fn mount_proxy_id(collection: Collection, mount_id: &str) -> String {
    let name = match collection {
        Collection::Suspension => "suspension",
        Collection::Closure => "closure",
    };
    format!("live-proxy:mount:{name}/{mount_id}")
}

pub(crate) fn mirror_gasket_proxy_id(support_id: &str) -> String {
    format!("live-proxy:mirror:gasket:{support_id}")
}

pub(crate) fn mirror_gasket_upper_proxy_id(support_id: &str) -> String {
    format!("live-proxy:mirror:gasket:{support_id}:upper")
}

pub(crate) fn mirror_gasket_stem_proxy_id(support_id: &str) -> String {
    format!("live-proxy:mirror:gasket:{support_id}:stem")
}

pub(crate) fn mirror_mount_proxy_id(collection: Collection, mount_id: &str) -> String {
    let name = match collection {
        Collection::Suspension => "suspension",
        Collection::Closure => "closure",
    };
    format!("live-proxy:mirror:mount:{name}/{mount_id}")
}

pub(crate) fn mag_pocket_lower_proxy_id(mount_id: &str) -> String {
    format!("live-proxy:mag-pocket:{mount_id}:lower")
}

pub(crate) fn mag_pocket_upper_proxy_id(mount_id: &str) -> String {
    format!("live-proxy:mag-pocket:{mount_id}:upper")
}

pub(crate) fn mirror_mag_pocket_lower_proxy_id(mount_id: &str) -> String {
    format!("live-proxy:mirror:mag-pocket:{mount_id}:lower")
}

pub(crate) fn mirror_mag_pocket_upper_proxy_id(mount_id: &str) -> String {
    format!("live-proxy:mirror:mag-pocket:{mount_id}:upper")
}

pub(crate) fn mag_rail_lower_proxy_id(rail_id: &str) -> String {
    format!("live-proxy:mag-rail:{rail_id}:lower")
}

pub(crate) fn mag_rail_upper_proxy_id(rail_id: &str) -> String {
    format!("live-proxy:mag-rail:{rail_id}:upper")
}

pub(crate) fn mag_rail_land_proxy_id(rail_id: &str) -> String {
    format!("live-proxy:mag-rail:{rail_id}:land")
}

pub(crate) fn mirror_mag_rail_lower_proxy_id(rail_id: &str) -> String {
    format!("live-proxy:mirror:mag-rail:{rail_id}:lower")
}

pub(crate) fn mirror_mag_rail_upper_proxy_id(rail_id: &str) -> String {
    format!("live-proxy:mirror:mag-rail:{rail_id}:upper")
}

pub(crate) fn mirror_mag_rail_land_proxy_id(rail_id: &str) -> String {
    format!("live-proxy:mirror:mag-rail:{rail_id}:land")
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum CachedProxyPose {
    Translation(Vec2),
    Rigid2d(Pose2),
    Rigid3d(Pose3),
}

/// Everything that changes a proxy's mesh other than where it sits, so a moved
/// part is posed and a resized one rebuilt. Lengths are quantised to 0.1 µm so
/// rounding in a rotated frame does not rebuild.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum ProxyShapeKey {
    ScrewBore {
        radius_bits: u64,
        hole_bits: u64,
        z0_bits: u64,
        z1_bits: u64,
    },
    GasketBox {
        len_bits: u64,
        wid_bits: u64,
        z0_bits: u64,
        z1_bits: u64,
        upper: bool,
    },
    TadpolePart {
        part: u8,
        radius_bits: u64,
        z0_bits: u64,
        z1_bits: u64,
    },
    MagnetPocket {
        side: u8,
        radius_bits: u64,
        z0_bits: u64,
        z1_bits: u64,
    },
    MagneticRailBar {
        side: u8,
        handed: i8,
        pts: usize,
        len_bits: u64,
        wid_bits: u64,
        z0_bits: u64,
        z1_bits: u64,
    },
    MagneticRailDiscs {
        side: u8,
        handed: i8,
        count: usize,
        spacing_bits: u64,
        len_bits: u64,
        wid_bits: u64,
        z0_bits: u64,
        z1_bits: u64,
    },
    MagneticRailLand {
        handed: i8,
        offset_bits: u64,
        len_bits: u64,
        wid_bits: u64,
        z0_bits: u64,
        z1_bits: u64,
    },
    Battery {
        sx_bits: u64,
        sy_bits: u64,
        sz_bits: u64,
        exit_local_x_bits: u64,
        exit_local_y_bits: u64,
        /// Height of a flat cell; `None` when a rigid pose places it.
        z_bits: Option<u64>,
    },
}

fn bits(value: f64) -> u64 {
    // Adding zero folds -0.0 into 0.0.
    ((value * 1e4).round() / 1e4 + 0.0).to_bits()
}

/// What a proxy looks like at its current pose.
enum ProxyPrimitive<'a> {
    Cylinder {
        center: Vec2,
        radius: f64,
        hole_radius: Option<f64>,
        z_band: (f64, f64),
    },
    OrientedBox {
        center: Vec2,
        tangent: Vec2,
        length: f64,
        width: f64,
        z_band: (f64, f64),
    },
    ExtrudedRing {
        ring: &'a [Vec2],
        z_band: (f64, f64),
    },
    DiscArray {
        centers: &'a [Vec2],
        radius: f64,
        z_band: (f64, f64),
    },
    BatteryAssembly {
        battery: &'a MechanicalBattery,
        z_center: f32,
        pose: Option<Pose3>,
    },
}

/// One proxy of one hardware item. Its identity, pose and mesh all come from
/// the same value, so the cache key cannot drift from the geometry.
struct HardwareProxySpec<'a> {
    proxy_id: String,
    /// Mesh id when it differs from the proxy id: the compiled stack layer, so
    /// the host ranks the proxy like that layer in exploded view.
    layer_id: Option<String>,
    shape_key: ProxyShapeKey,
    pose: CachedProxyPose,
    explosion_group: Option<ExplosionGroup>,
    primitive: ProxyPrimitive<'a>,
}

impl HardwareProxySpec<'_> {
    /// `None` for non-finite or degenerate geometry.
    fn build_mesh(&self) -> Option<SceneMeshEntry> {
        let id = self.layer_id.as_deref().unwrap_or(&self.proxy_id);
        let mut mesh = match self.primitive {
            ProxyPrimitive::Cylinder {
                center,
                radius,
                hole_radius,
                z_band,
            } => boss_cylinder_proxy(id, center, radius, z_band, hole_radius)?,
            ProxyPrimitive::OrientedBox {
                center,
                tangent,
                length,
                width,
                z_band,
            } => oriented_box_proxy(id, center, tangent, length, width, z_band)?,
            ProxyPrimitive::ExtrudedRing { ring, z_band } => {
                let (low, high) = z_band;
                if !low.is_finite() || !high.is_finite() || high <= low {
                    return None;
                }
                let mesh = extruded_polygon_mesh(ring, z_band.0, z_band.1, None)?;
                if mesh.positions.is_empty() {
                    return None;
                }
                triangle_entry(id, mesh.positions, mesh.normals)
            }
            ProxyPrimitive::DiscArray {
                centers,
                radius,
                z_band,
            } => {
                let (mut positions, mut normals) = (Vec::new(), Vec::new());
                for &center in centers {
                    let disc = boss_cylinder_proxy(id, center, radius, z_band, None)?;
                    positions.extend_from_slice(&disc.positions);
                    normals.extend_from_slice(&disc.normals);
                }
                triangle_entry(id, positions, normals)
            }
            // The battery body keeps its own id and explosion group.
            ProxyPrimitive::BatteryAssembly {
                battery,
                z_center,
                pose,
            } => return build_battery_mesh(battery, z_center, pose, BATTERY_POUCH_COLOR),
        };
        if let Some(group) = self.explosion_group {
            mesh.explosion_group = Some(group.as_str().into());
        }
        Some(mesh)
    }
}

fn triangle_entry(id: &str, positions: Vec<f32>, normals: Vec<f32>) -> SceneMeshEntry {
    SceneMeshEntry {
        id: id.to_owned(),
        name: None,
        color: None,
        explosion_group: None,
        positions: positions.into(),
        normals: normals.into(),
        colors: None,
        lines: None,
        edge_starts: None,
        edge_ends: None,
    }
}

/// The proxy ids one item's `geometry` draws under.
pub(crate) fn placement_proxy_ids(item_id: &str, geometry: &PlacementGeometry) -> Vec<String> {
    lower_hardware_proxies(item_id, geometry, false)
        .into_iter()
        .map(|spec| spec.proxy_id)
        .collect()
}

fn lower_hardware_proxies<'a>(
    item_id: &str,
    geometry: &'a PlacementGeometry,
    mirrored: bool,
) -> Vec<HardwareProxySpec<'a>> {
    let pick = |primary: fn(&str) -> String, mirror: fn(&str) -> String| {
        if mirrored {
            mirror(item_id)
        } else {
            primary(item_id)
        }
    };
    match geometry {
        PlacementGeometry::ScrewBore(bore) => {
            let radius = bore.outer_radius.max(bore.bore_radius);
            let hole = (bore.bore_radius > 0.0 && bore.bore_radius < radius - 1e-5)
                .then_some(bore.bore_radius);
            vec![HardwareProxySpec {
                proxy_id: if mirrored {
                    mirror_mount_proxy_id(bore.collection, item_id)
                } else {
                    mount_proxy_id(bore.collection, item_id)
                },
                layer_id: None,
                shape_key: ProxyShapeKey::ScrewBore {
                    radius_bits: bits(radius),
                    hole_bits: bits(hole.unwrap_or(0.0)),
                    z0_bits: bits(bore.z_band.0),
                    z1_bits: bits(bore.z_band.1),
                },
                pose: CachedProxyPose::Translation(bore.at),
                explosion_group: Some(ExplosionGroup::BottomShell),
                primitive: ProxyPrimitive::Cylinder {
                    center: bore.at,
                    radius,
                    hole_radius: hole,
                    z_band: bore.z_band,
                },
            }]
        }
        PlacementGeometry::GasketSolid(solid) => {
            let lower_id = pick(gasket_proxy_id, mirror_gasket_proxy_id);
            let upper_id = pick(gasket_upper_proxy_id, mirror_gasket_upper_proxy_id);
            if let Some(pin) = &solid.tadpole {
                // Lower bulb, stem through the carrier hole, upper bulb.
                let stem_id = pick(gasket_stem_proxy_id, mirror_gasket_stem_proxy_id);
                return [
                    (
                        lower_id,
                        "tadpole",
                        pin.bulb_radius,
                        Some(solid.z_band),
                        ExplosionGroup::LowerGasket,
                    ),
                    (
                        stem_id,
                        "tadpole-stem",
                        pin.stem_radius,
                        pin.stem_z_band,
                        pin.stem_explosion_group,
                    ),
                    (
                        upper_id,
                        "tadpole-upper",
                        pin.bulb_radius,
                        solid.upper_z_band,
                        ExplosionGroup::UpperGasket,
                    ),
                ]
                .into_iter()
                .zip(0u8..)
                .filter_map(|((proxy_id, layer, radius, band, group), part)| {
                    let band = band?;
                    Some(HardwareProxySpec {
                        proxy_id,
                        layer_id: Some(format!("gasket:{}:{layer}", solid.support_id)),
                        shape_key: ProxyShapeKey::TadpolePart {
                            part,
                            radius_bits: bits(radius),
                            z0_bits: bits(band.0),
                            z1_bits: bits(band.1),
                        },
                        pose: CachedProxyPose::Translation(pin.pin_at),
                        explosion_group: Some(group),
                        primitive: ProxyPrimitive::Cylinder {
                            center: pin.pin_at,
                            radius,
                            hole_radius: None,
                            z_band: band,
                        },
                    })
                })
                .collect();
            }
            let center = solid_pad_center(solid);
            let pose = CachedProxyPose::Rigid2d(Pose2 {
                at: center,
                rotation: solid.tangent.y.atan2(solid.tangent.x).to_degrees(),
            });
            [
                (
                    lower_id,
                    Some(solid.z_band),
                    false,
                    ExplosionGroup::LowerGasket,
                ),
                (
                    upper_id,
                    solid.upper_z_band,
                    true,
                    ExplosionGroup::UpperGasket,
                ),
            ]
            .into_iter()
            .filter_map(|(proxy_id, band, upper, group)| {
                let band = band?;
                Some(HardwareProxySpec {
                    proxy_id,
                    layer_id: None,
                    shape_key: ProxyShapeKey::GasketBox {
                        len_bits: bits(solid.length),
                        wid_bits: bits(solid.width),
                        z0_bits: bits(band.0),
                        z1_bits: bits(band.1),
                        upper,
                    },
                    pose,
                    explosion_group: Some(group),
                    primitive: ProxyPrimitive::OrientedBox {
                        center,
                        tangent: solid.tangent,
                        length: solid.length,
                        width: solid.width,
                        z_band: band,
                    },
                })
            })
            .collect()
        }
        PlacementGeometry::MagnetPocket(pocket) => [
            (
                pick(mag_pocket_lower_proxy_id, mirror_mag_pocket_lower_proxy_id),
                pocket.lower_z_band,
                ExplosionGroup::BottomShell,
            ),
            (
                pick(mag_pocket_upper_proxy_id, mirror_mag_pocket_upper_proxy_id),
                pocket.upper_z_band,
                ExplosionGroup::TopShell,
            ),
        ]
        .into_iter()
        .zip(0u8..)
        .map(|((proxy_id, band, group), side)| HardwareProxySpec {
            proxy_id,
            layer_id: None,
            shape_key: ProxyShapeKey::MagnetPocket {
                side,
                radius_bits: bits(pocket.pocket_radius),
                z0_bits: bits(band.0),
                z1_bits: bits(band.1),
            },
            pose: CachedProxyPose::Translation(pocket.at),
            explosion_group: Some(group),
            primitive: ProxyPrimitive::Cylinder {
                center: pocket.at,
                radius: pocket.pocket_radius,
                hole_radius: None,
                z_band: band,
            },
        })
        .collect(),
        PlacementGeometry::MagneticRail(rail) => lower_rail_proxies(
            rail,
            [
                pick(mag_rail_lower_proxy_id, mirror_mag_rail_lower_proxy_id),
                pick(mag_rail_upper_proxy_id, mirror_mag_rail_upper_proxy_id),
                pick(mag_rail_land_proxy_id, mirror_mag_rail_land_proxy_id),
            ],
        ),
        PlacementGeometry::Battery(cell) => {
            let battery = &cell.battery;
            let (sin, cos) = battery.angle_deg.to_radians().sin_cos();
            let (dx, dy) = (
                battery.cable_exit.x - battery.at.x,
                battery.cable_exit.y - battery.at.y,
            );
            let z_center = (cell.z_band.0 + cell.z_band.1) / 2.0;
            vec![HardwareProxySpec {
                proxy_id: if mirrored {
                    "live-proxy:mirror:battery".to_owned()
                } else {
                    "live-proxy:battery".to_owned()
                },
                layer_id: None,
                shape_key: ProxyShapeKey::Battery {
                    sx_bits: bits(battery.size.x),
                    sy_bits: bits(battery.size.y),
                    sz_bits: bits(battery.size.z),
                    exit_local_x_bits: bits(dx * cos + dy * sin),
                    exit_local_y_bits: bits(dy * cos - dx * sin),
                    z_bits: cell.pose.is_none().then(|| bits(z_center)),
                },
                pose: cell.pose.map_or(
                    CachedProxyPose::Rigid2d(Pose2 {
                        at: battery.at,
                        rotation: battery.angle_deg,
                    }),
                    CachedProxyPose::Rigid3d,
                ),
                explosion_group: None,
                primitive: ProxyPrimitive::BatteryAssembly {
                    battery,
                    z_center: z_center as f32,
                    pose: cell.pose,
                },
            }]
        }
    }
}

/// `ids` are the rail's `[lower, upper, land]` proxy ids.
fn lower_rail_proxies(rail: &MagneticRailGeometry, ids: [String; 3]) -> Vec<HardwareProxySpec<'_>> {
    let tangent_len = rail.tangent.x.hypot(rail.tangent.y);
    if !tangent_len.is_finite() || tangent_len <= f64::EPSILON {
        return Vec::new();
    }
    let pose = CachedProxyPose::Rigid2d(Pose2 {
        at: rail.channel_center,
        rotation: rail.tangent.y.atan2(rail.tangent.x).to_degrees(),
    });
    let handed: i8 = if rail.tangent.x * rail.normal.y - rail.tangent.y * rail.normal.x >= 0.0 {
        1
    } else {
        -1
    };
    let [lower_id, upper_id, land_id] = ids;
    let spec = |proxy_id, shape_key, group, primitive| HardwareProxySpec {
        proxy_id,
        layer_id: None,
        shape_key,
        pose,
        explosion_group: Some(group),
        primitive,
    };
    match rail.profile {
        MagneticRailProfile::Bar { .. } => {
            let upper_ring = rail
                .upper_channel_footprint
                .as_deref()
                .unwrap_or(&rail.channel_footprint);
            [
                (
                    lower_id,
                    rail.channel_footprint.as_slice(),
                    rail.lower_z_band,
                    ExplosionGroup::BottomShell,
                ),
                (
                    upper_id,
                    upper_ring,
                    rail.upper_z_band,
                    ExplosionGroup::TopShell,
                ),
            ]
            .into_iter()
            .zip(0u8..)
            .map(|((proxy_id, ring, band, group), side)| {
                let key = ProxyShapeKey::MagneticRailBar {
                    side,
                    handed,
                    pts: ring.len(),
                    len_bits: bits(rail.length),
                    wid_bits: bits(rail.channel_width),
                    z0_bits: bits(band.0),
                    z1_bits: bits(band.1),
                };
                spec(
                    proxy_id,
                    key,
                    group,
                    ProxyPrimitive::ExtrudedRing { ring, z_band: band },
                )
            })
            .collect()
        }
        MagneticRailProfile::DiscArray { spacing_mm } => {
            let channel_offset = (rail.channel_center.x - rail.at.x) * rail.normal.x
                + (rail.channel_center.y - rail.at.y) * rail.normal.y;
            let land = spec(
                land_id,
                ProxyShapeKey::MagneticRailLand {
                    handed,
                    offset_bits: bits(channel_offset),
                    len_bits: bits(rail.length),
                    wid_bits: bits(rail.land_width),
                    z0_bits: bits(rail.land_z_band.0),
                    z1_bits: bits(rail.land_z_band.1),
                },
                ExplosionGroup::BottomShell,
                ProxyPrimitive::ExtrudedRing {
                    ring: &rail.land_footprint,
                    z_band: rail.land_z_band,
                },
            );
            let discs = [
                (lower_id, rail.lower_z_band, ExplosionGroup::BottomShell),
                (upper_id, rail.upper_z_band, ExplosionGroup::TopShell),
            ]
            .into_iter()
            .zip(0u8..)
            .map(|((proxy_id, band, group), side)| {
                let key = ProxyShapeKey::MagneticRailDiscs {
                    side,
                    handed,
                    count: rail.disc_centers.len(),
                    spacing_bits: bits(spacing_mm),
                    len_bits: bits(rail.length),
                    wid_bits: bits(rail.channel_width),
                    z0_bits: bits(band.0),
                    z1_bits: bits(band.1),
                };
                let primitive = if rail.disc_centers.is_empty() {
                    ProxyPrimitive::ExtrudedRing {
                        ring: &rail.channel_footprint,
                        z_band: band,
                    }
                } else {
                    ProxyPrimitive::DiscArray {
                        centers: &rail.disc_centers,
                        radius: rail.channel_width / 2.0,
                        z_band: band,
                    }
                };
                spec(proxy_id, key, group, primitive)
            });
            std::iter::once(land).chain(discs).collect()
        }
    }
}

#[derive(Clone)]
struct CachedPlacementProxy {
    proxy_id: String,
    shape_key: ProxyShapeKey,
    baseline: CachedProxyPose,
    mesh: SceneMeshEntry,
}

/// Cached full-size placement proxy meshes so live drags and keyboard nudges
/// keep `Rc` mesh identity steady across frames while transforming by pose delta.
#[derive(Default)]
pub(crate) struct PlacementLiveCache {
    mirror_transform: Option<[f64; 16]>,
    proxies: Vec<CachedPlacementProxy>,
    #[cfg(test)]
    pub(crate) rebuild_calls: usize,
}

impl PlacementLiveCache {
    pub(crate) fn clear(&mut self) {
        self.mirror_transform = None;
        self.proxies.clear();
    }
}

fn transform_point_2d(matrix: &[f64; 16], point: Vec2) -> Vec2 {
    Vec2 {
        x: matrix[0] * point.x + matrix[4] * point.y + matrix[12],
        y: matrix[1] * point.x + matrix[5] * point.y + matrix[13],
    }
}

fn transform_vector_2d(matrix: &[f64; 16], vec: Vec2) -> Vec2 {
    Vec2 {
        x: matrix[0] * vec.x + matrix[4] * vec.y,
        y: matrix[1] * vec.x + matrix[5] * vec.y,
    }
}

fn solid_pad_center(solid: &GasketSolidGeometry) -> Vec2 {
    if solid.footprint.is_empty() {
        return solid.at;
    }
    let count = solid.footprint.len() as f64;
    let sum = solid
        .footprint
        .iter()
        .fold(Vec2::default(), |acc, pt| Vec2 {
            x: acc.x + pt.x,
            y: acc.y + pt.y,
        });
    Vec2 {
        x: sum.x / count,
        y: sum.y / count,
    }
}

fn transform_geometry_2d(geometry: &PlacementGeometry, matrix: &[f64; 16]) -> PlacementGeometry {
    match geometry {
        PlacementGeometry::ScrewBore(bore) => PlacementGeometry::ScrewBore(ScrewBoreGeometry {
            at: transform_point_2d(matrix, bore.at),
            ..bore.clone()
        }),
        PlacementGeometry::GasketSolid(solid) => {
            PlacementGeometry::GasketSolid(GasketSolidGeometry {
                tadpole: solid.tadpole.as_ref().map(|pin| TadpolePinGeometry {
                    pin_at: transform_point_2d(matrix, pin.pin_at),
                    ..pin.clone()
                }),
                at: transform_point_2d(matrix, solid.at),
                tangent: transform_vector_2d(matrix, solid.tangent),
                normal: transform_vector_2d(matrix, solid.normal),
                footprint: solid
                    .footprint
                    .iter()
                    .map(|pt| transform_point_2d(matrix, *pt))
                    .collect(),
                ..solid.clone()
            })
        }
        PlacementGeometry::MagnetPocket(pocket) => {
            PlacementGeometry::MagnetPocket(MagnetPocketGeometry {
                at: transform_point_2d(matrix, pocket.at),
                ..pocket.clone()
            })
        }
        PlacementGeometry::MagneticRail(rail) => {
            PlacementGeometry::MagneticRail(MagneticRailGeometry {
                at: transform_point_2d(matrix, rail.at),
                channel_center: transform_point_2d(matrix, rail.channel_center),
                tangent: transform_vector_2d(matrix, rail.tangent),
                normal: transform_vector_2d(matrix, rail.normal),
                channel_footprint: rail
                    .channel_footprint
                    .iter()
                    .map(|pt| transform_point_2d(matrix, *pt))
                    .collect(),
                upper_channel_footprint: rail.upper_channel_footprint.as_ref().map(|pts| {
                    pts.iter()
                        .map(|pt| transform_point_2d(matrix, *pt))
                        .collect()
                }),
                land_footprint: rail
                    .land_footprint
                    .iter()
                    .map(|pt| transform_point_2d(matrix, *pt))
                    .collect(),
                disc_centers: rail
                    .disc_centers
                    .iter()
                    .map(|pt| transform_point_2d(matrix, *pt))
                    .collect(),
                ..rail.clone()
            })
        }
        PlacementGeometry::Battery(battery) => PlacementGeometry::Battery(battery.clone()),
    }
}

/// Column-major motion carrying a mesh authored at `from` to `to`; `None` when
/// it has not moved.
fn pose_delta(from: CachedProxyPose, to: CachedProxyPose) -> Option<[f32; 16]> {
    match (from, to) {
        (CachedProxyPose::Translation(from), CachedProxyPose::Translation(to)) => {
            ((from.x - to.x).abs() > 1e-6 || (from.y - to.y).abs() > 1e-6)
                .then(|| live_translation_matrix(from, to))
        }
        (CachedProxyPose::Rigid2d(from), CachedProxyPose::Rigid2d(to)) => {
            ((from.at.x - to.at.x).abs() > 1e-6
                || (from.at.y - to.at.y).abs() > 1e-6
                || (from.rotation - to.rotation).abs() > 1e-5)
                .then(|| rigid_2d_delta_matrix(from, to, None))
        }
        (CachedProxyPose::Rigid3d(from), CachedProxyPose::Rigid3d(to)) => {
            (from != to).then(|| rigid_3d_delta_matrix(from, to))
        }
        // A change of pose kind changes the shape key, so it rebuilds.
        _ => None,
    }
}

/// `to · from⁻¹` for two rigid frames.
fn rigid_3d_delta_matrix(from: Pose3, to: Pose3) -> [f32; 16] {
    let columns =
        |pose: Pose3| [pose.x_axis, pose.y_axis, pose.z_axis].map(|axis| [axis.x, axis.y, axis.z]);
    let (f, t) = (columns(from), columns(to));
    // Rotation R = T·Fᵀ, stored by columns.
    let rotation: [[f64; 3]; 3] =
        std::array::from_fn(|c| std::array::from_fn(|r| (0..3).map(|k| t[k][r] * f[k][c]).sum()));
    let origin = |v: Vec3| [v.x, v.y, v.z];
    let (from_origin, to_origin) = (origin(from.origin), origin(to.origin));
    let translation: [f64; 3] = std::array::from_fn(|r| {
        to_origin[r] - (0..3).map(|c| rotation[c][r] * from_origin[c]).sum::<f64>()
    });
    let mut matrix = [0.0f32; 16];
    for c in 0..3 {
        for r in 0..3 {
            matrix[c * 4 + r] = rotation[c][r] as f32;
        }
        matrix[12 + c] = translation[c] as f32;
    }
    matrix[15] = 1.0;
    matrix
}

fn placement_obstacle_severity(obstacle: &PlacementObstacle) -> HighlightSeverity {
    if obstacle.near {
        HighlightSeverity::Amber
    } else {
        HighlightSeverity::Red
    }
}

fn placement_blocker_scene_ids(
    obstacle: &PlacementObstacle,
    part_references: &BTreeMap<String, String>,
    item_proxy_ids: &BTreeMap<String, Vec<String>>,
) -> Vec<String> {
    let raw = obstacle.blocker_id.trim();
    let mut ids = match obstacle.kind {
        PlacementObstacleKind::CaseWall | PlacementObstacleKind::CaseExterior => {
            vec!["bottom".to_owned(), "top".to_owned()]
        }
        PlacementObstacleKind::CutoutHole => {
            vec![
                "bottom".to_owned(),
                "top".to_owned(),
                "plate".to_owned(),
                raw.to_owned(),
            ]
        }
        PlacementObstacleKind::Pcb => vec!["pcb".to_owned()],
        PlacementObstacleKind::SiblingGasket => {
            vec![
                format!("gasket:{raw}:lower"),
                format!("gasket:{raw}:upper"),
                format!("gasket:{raw}:tadpole"),
                format!("gasket:{raw}:tadpole-stem"),
                format!("gasket:{raw}:tadpole-upper"),
            ]
        }
        PlacementObstacleKind::KeycapEnvelope => vec![format!("keycap:{raw}"), raw.to_owned()],
        PlacementObstacleKind::Switch
        | PlacementObstacleKind::PlateCutout
        | PlacementObstacleKind::HotswapSocket
        | PlacementObstacleKind::Controller
        | PlacementObstacleKind::Component
        | PlacementObstacleKind::Stabilizer
        | PlacementObstacleKind::Battery
        | PlacementObstacleKind::PortOpening
        | PlacementObstacleKind::SiblingMount
        | PlacementObstacleKind::SiblingMagneticRail => vec![raw.to_owned()],
        PlacementObstacleKind::StepLip | PlacementObstacleKind::MagneticFit => {
            vec!["bottom".to_owned(), "top".to_owned(), "top-case".to_owned()]
        }
    };
    if let Some(reference) = part_references.get(raw)
        && !ids.iter().any(|existing| existing == reference)
    {
        ids.push(reference.clone());
    }
    if let Some(proxies) = item_proxy_ids.get(raw) {
        for proxy_id in proxies {
            if !ids.iter().any(|existing| existing == proxy_id) {
                ids.push(proxy_id.clone());
            }
        }
    }
    ids
}

fn placement_callout_text(
    obstacle: &PlacementObstacle,
    part_references: &BTreeMap<String, String>,
) -> String {
    let raw = obstacle.blocker_id.trim();
    let label = part_references
        .get(raw)
        .filter(|_| {
            matches!(
                obstacle.kind,
                PlacementObstacleKind::Switch
                    | PlacementObstacleKind::HotswapSocket
                    | PlacementObstacleKind::Controller
                    | PlacementObstacleKind::Component
                    | PlacementObstacleKind::Stabilizer
            )
        })
        .map_or(obstacle.label.as_str(), String::as_str);
    if !obstacle.near {
        format!("\u{26a0} -{:.1} mm \u{b7} {label}", obstacle.deficit_mm)
    } else {
        format!("{:.1} mm clear \u{b7} {label}", -obstacle.deficit_mm)
    }
}

fn best_obstacle_in(eval: &PlacementEvaluation) -> Option<&PlacementObstacle> {
    eval.obstacles.iter().max_by(|a, b| {
        (!a.near)
            .cmp(&(!b.near))
            .then_with(|| a.deficit_mm.total_cmp(&b.deficit_mm))
    })
}

/// Format the worst obstruction callout for `focus_item_id` (falling back to the
/// worst obstacle across the whole draft if `focus_item_id` has none).
pub(crate) fn placement_worst_callout(
    evaluations: &[PlacementEvaluation],
    focus_item_id: Option<&str>,
    part_references: &BTreeMap<String, String>,
) -> Option<LiveCallout> {
    let focused = focus_item_id
        .and_then(|id| evaluations.iter().find(|eval| eval.item_id == id))
        .and_then(best_obstacle_in);
    let obstacle = focused.or_else(|| {
        evaluations
            .iter()
            .filter_map(best_obstacle_in)
            .max_by(|a, b| {
                (!a.near)
                    .cmp(&(!b.near))
                    .then_with(|| a.deficit_mm.total_cmp(&b.deficit_mm))
            })
    })?;
    Some(LiveCallout {
        text: placement_callout_text(obstacle, part_references),
        at: obstacle.marker_pose.at,
        z: obstacle.marker_pose.z,
        red: !obstacle.near,
    })
}

/// Build full-size primary + mirrored-partner proxies and per-obstruction
/// highlights (`HighlightSeverity::Red` / `Amber`) for a placement draft.
pub(crate) fn build_placement_live_frame(
    cache: &mut PlacementLiveCache,
    evaluations: &[PlacementEvaluation],
    mirror_transform: Option<[f64; 16]>,
    part_references: &BTreeMap<String, String>,
    focus_item_id: Option<&str>,
) -> (LivePreviewBuffers, Option<LiveCallout>) {
    if cache.mirror_transform != mirror_transform {
        cache.clear();
        cache.mirror_transform = mirror_transform;
    }

    let mut desired: Vec<(&str, Cow<'_, PlacementGeometry>, bool)> = Vec::new();
    for eval in evaluations {
        if let Some(geometry) = eval.geometry.as_ref() {
            desired.push((&eval.item_id, Cow::Borrowed(geometry), false));
        }
        if let (Some(mirrored), Some(matrix)) = (eval.mirrored.as_ref(), mirror_transform.as_ref())
        {
            let world = transform_geometry_2d(mirrored, matrix);
            desired.push((&eval.item_id, Cow::Owned(world), true));
        }
    }

    // Matching cache entries keep their `Rc` mesh buffers, so live drags only
    // ship pose matrices.
    let mut next_cached = Vec::with_capacity(cache.proxies.len());
    let mut live_poses: Vec<(String, [f32; 16])> = Vec::new();
    let mut item_proxy_ids: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (item_id, geometry, mirrored) in &desired {
        #[cfg(test)]
        let mut rebuilt = false;
        for spec in lower_hardware_proxies(item_id, geometry, *mirrored) {
            let cached = cache
                .proxies
                .iter()
                .find(|entry| entry.proxy_id == spec.proxy_id && entry.shape_key == spec.shape_key);
            let entry = if let Some(existing) = cached {
                if let Some(matrix) = pose_delta(existing.baseline, spec.pose) {
                    live_poses.push((spec.proxy_id, matrix));
                }
                existing.clone()
            } else {
                #[cfg(test)]
                if !std::mem::replace(&mut rebuilt, true) {
                    cache.rebuild_calls += 1;
                }
                let Some(mesh) = spec.build_mesh() else {
                    continue;
                };
                CachedPlacementProxy {
                    proxy_id: spec.proxy_id,
                    shape_key: spec.shape_key,
                    baseline: spec.pose,
                    mesh,
                }
            };
            item_proxy_ids
                .entry((*item_id).to_owned())
                .or_default()
                .push(entry.proxy_id.clone());
            next_cached.push(entry);
        }
    }
    cache.proxies = next_cached;

    let mut buffers = LivePreviewBuffers {
        proxies: cache
            .proxies
            .iter()
            .map(|entry| LiveProxy {
                id: entry.proxy_id.clone(),
                mesh: entry.mesh.clone(),
            })
            .collect(),
        ..LivePreviewBuffers::default()
    };
    for (id, matrix) in live_poses {
        push_live_pose(&mut buffers, &id, matrix);
    }

    let mut tints: BTreeMap<String, HighlightSeverity> = BTreeMap::new();
    for eval in evaluations {
        for obstacle in &eval.obstacles {
            let severity = placement_obstacle_severity(obstacle);
            let item_proxies = item_proxy_ids
                .get(&eval.item_id)
                .into_iter()
                .flat_map(|v| v.iter().cloned());
            let blocker_ids =
                placement_blocker_scene_ids(obstacle, part_references, &item_proxy_ids);
            for target_id in item_proxies.chain(blocker_ids) {
                tints
                    .entry(target_id)
                    .and_modify(|existing| {
                        if severity == HighlightSeverity::Red {
                            *existing = HighlightSeverity::Red;
                        }
                    })
                    .or_insert(severity);
            }
        }
    }
    buffers.highlights = tints
        .into_iter()
        .map(|(id, severity)| LiveHighlight { id, severity })
        .collect();
    let callout = placement_worst_callout(evaluations, focus_item_id, part_references);
    (buffers, callout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_core_mechanical::mechanical::MarkerPose;
    use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::BatteryProxyGeometry;
    use std::rc::Rc;

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2 { x, y }
    }

    #[test]
    fn placement_live_frame_builds_primary_and_mirrored_proxies_reuses_buffers_and_tints() {
        use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::ScrewThread;
        use boardstudio_web_ui_shared::viewport_3d::HalfSceneIdentity;

        let mut cache = PlacementLiveCache::default();
        let mirror = HalfSceneIdentity::mirror_x_pose("right", "board", 50.0, 0.0, 0.0).transform;
        let bore = ScrewBoreGeometry {
            mount_id: "m1".into(),
            board_id: "board".into(),
            collection: Collection::Suspension,
            thread: ScrewThread::M2,
            at: v(20.0, 20.0),
            bore_radius: 1.1,
            outer_radius: 2.25,
            z_band: (-2.0, 2.0),
        };
        let mirrored_bore = ScrewBoreGeometry {
            at: v(80.0, 20.0),
            board_id: "board".into(),
            ..bore.clone()
        };
        let solid = GasketSolidGeometry {
            support_id: "g1".into(),
            board_id: "board".into(),
            at: v(10.0, 30.0),
            tangent: v(1.0, 0.0),
            normal: v(0.0, 1.0),
            length: 10.0,
            width: 3.0,
            footprint: vec![v(5.0, 30.0), v(15.0, 30.0), v(15.0, 33.0), v(5.0, 33.0)],
            z_band: (1.5, 3.0),
            upper_z_band: Some((3.5, 4.5)),
            tadpole: None,
        };
        let evals = vec![
            PlacementEvaluation {
                item_id: "m1".into(),
                geometry: Some(PlacementGeometry::ScrewBore(bore.clone())),
                obstacles: vec![
                    PlacementObstacle {
                        blocker_id: "port-usb".into(),
                        kind: PlacementObstacleKind::PortOpening,
                        label: "USB-C opening".into(),
                        deficit_mm: 0.7,
                        near: false,
                        marker_pose: MarkerPose {
                            at: v(20.0, 20.0),
                            z: 1.0,
                        },
                    },
                    PlacementObstacle {
                        blocker_id: "pcb".into(),
                        kind: PlacementObstacleKind::Pcb,
                        label: "PCB".into(),
                        deficit_mm: -0.2,
                        near: true,
                        marker_pose: MarkerPose {
                            at: v(21.0, 20.0),
                            z: 1.0,
                        },
                    },
                ],
                mirrored: Some(PlacementGeometry::ScrewBore(mirrored_bore.clone())),
            },
            PlacementEvaluation {
                item_id: "g1".into(),
                geometry: Some(PlacementGeometry::GasketSolid(solid.clone())),
                obstacles: vec![],
                mirrored: Some(PlacementGeometry::GasketSolid(solid)),
            },
        ];
        let mut refs = BTreeMap::new();
        refs.insert("part-sw".into(), "SW1".into());

        let (frame1, callout1) =
            build_placement_live_frame(&mut cache, &evals, Some(mirror), &refs, Some("m1"));
        // Primary mount (1) + mirrored mount (1) + primary gasket (lower+upper=2) + mirrored gasket (2) = 6 proxies.
        assert_eq!(frame1.proxies.len(), 6);
        assert!(
            frame1
                .proxies
                .iter()
                .any(|p| p.id == "live-proxy:mount:suspension/m1")
        );
        assert!(
            frame1
                .proxies
                .iter()
                .any(|p| p.id == "live-proxy:mirror:mount:suspension/m1")
        );
        assert!(
            frame1
                .proxies
                .iter()
                .any(|p| p.id == "live-proxy:mirror:gasket:g1:upper")
        );
        // Per-obstruction severity tints on both primary & mirrored mount proxies, plus port-usb & pcb.
        assert!(frame1.highlights.iter().any(|h| {
            h.id == "live-proxy:mount:suspension/m1" && h.severity == HighlightSeverity::Red
        }));
        assert!(frame1.highlights.iter().any(|h| {
            h.id == "live-proxy:mirror:mount:suspension/m1" && h.severity == HighlightSeverity::Red
        }));
        assert!(
            frame1
                .highlights
                .iter()
                .any(|h| h.id == "port-usb" && h.severity == HighlightSeverity::Red)
        );
        assert!(
            frame1
                .highlights
                .iter()
                .any(|h| h.id == "pcb" && h.severity == HighlightSeverity::Amber)
        );
        let callout = callout1.expect("callout present");
        assert!(callout.red);
        assert!(callout.text.contains("USB-C opening"));

        // Drag/nudge move keeps Rc::ptr_eq on proxy mesh buffers and pushes live poses.
        let mut evals_moved = evals.clone();
        if let Some(PlacementGeometry::ScrewBore(ref mut b)) = evals_moved[0].geometry {
            b.at.x += 0.5;
        }
        if let Some(PlacementGeometry::ScrewBore(ref mut b)) = evals_moved[0].mirrored {
            b.at.x -= 0.5;
        }
        let (frame2, _) =
            build_placement_live_frame(&mut cache, &evals_moved, Some(mirror), &refs, Some("m1"));
        assert!(Rc::ptr_eq(
            &frame1.proxies[0].mesh.positions,
            &frame2.proxies[0].mesh.positions
        ));
        assert!(
            frame2
                .ids
                .iter()
                .any(|id| id == "live-proxy:mount:suspension/m1")
        );
        assert!(
            frame2
                .ids
                .iter()
                .any(|id| id == "live-proxy:mirror:mount:suspension/m1")
        );
        assert_eq!(frame2.matrices.len(), frame2.ids.len() * 16);
    }

    fn tadpole_solid(pin_at: Vec2) -> GasketSolidGeometry {
        GasketSolidGeometry {
            support_id: "t1".into(),
            board_id: "board".into(),
            at: v(10.0, 30.0),
            tangent: v(1.0, 0.0),
            normal: v(0.0, 1.0),
            length: 10.0,
            width: 3.0,
            footprint: vec![v(5.0, 30.0), v(15.0, 30.0), v(15.0, 33.0), v(5.0, 33.0)],
            z_band: (1.5, 3.0),
            upper_z_band: Some((3.5, 4.5)),
            tadpole: Some(TadpolePinGeometry {
                pin_at,
                bulb_radius: 1.725,
                stem_radius: 1.075,
                stem_z_band: Some((3.0, 3.5)),
                stem_explosion_group: ExplosionGroup::Plate,
            }),
        }
    }

    fn tadpole_eval(primary: Vec2, mirrored: Option<Vec2>) -> PlacementEvaluation {
        PlacementEvaluation {
            item_id: "t1".into(),
            geometry: Some(PlacementGeometry::GasketSolid(tadpole_solid(primary))),
            obstacles: vec![PlacementObstacle {
                blocker_id: "g2".into(),
                kind: PlacementObstacleKind::SiblingGasket,
                label: "g2 gasket".into(),
                deficit_mm: 0.4,
                near: false,
                marker_pose: MarkerPose {
                    at: primary,
                    z: 2.0,
                },
            }],
            mirrored: mirrored.map(|at| PlacementGeometry::GasketSolid(tadpole_solid(at))),
        }
    }

    fn proxy_center(proxy: &LiveProxy) -> Vec2 {
        let positions = &proxy.mesh.positions;
        let count = (positions.len() / 3) as f64;
        let (sx, sy) = positions.chunks(3).fold((0.0, 0.0), |(x, y), p| {
            (x + f64::from(p[0]), y + f64::from(p[1]))
        });
        v(sx / count, sy / count)
    }

    #[test]
    fn tadpole_live_preview_emits_layered_cylinders_reuses_buffers_and_mirrors() {
        use boardstudio_web_ui_shared::viewport_3d::HalfSceneIdentity;

        let mut cache = PlacementLiveCache::default();
        let refs = BTreeMap::new();
        let mirror = HalfSceneIdentity::mirror_x_pose("right", "board", 50.0, 0.0, 0.0).transform;
        let pin_at = v(10.0, 32.25);
        let (frame1, _) = build_placement_live_frame(
            &mut cache,
            &[tadpole_eval(pin_at, Some(pin_at))],
            Some(mirror),
            &refs,
            Some("t1"),
        );
        let primary_ids: Vec<&str> = frame1.proxies[..3].iter().map(|p| p.id.as_str()).collect();
        assert_eq!(
            primary_ids,
            [
                gasket_proxy_id("t1"),
                gasket_stem_proxy_id("t1"),
                gasket_upper_proxy_id("t1"),
            ]
        );
        let layer_ids: Vec<&str> = frame1.proxies[..3]
            .iter()
            .map(|p| p.mesh.id.as_str())
            .collect();
        assert_eq!(
            layer_ids,
            [
                "gasket:t1:tadpole",
                "gasket:t1:tadpole-stem",
                "gasket:t1:tadpole-upper"
            ]
        );
        let groups: Vec<Option<&str>> = frame1.proxies[..3]
            .iter()
            .map(|p| p.mesh.explosion_group.as_deref())
            .collect();
        assert_eq!(
            groups,
            [
                Some(ExplosionGroup::LowerGasket.as_str()),
                Some(ExplosionGroup::Plate.as_str()),
                Some(ExplosionGroup::UpperGasket.as_str()),
            ]
        );
        assert_eq!(
            cache.proxies[..3]
                .iter()
                .map(|p| &p.shape_key)
                .collect::<std::collections::HashSet<_>>()
                .len(),
            3
        );
        let expected_mirror = transform_point_2d(&mirror, pin_at);
        for (idx, id) in [
            mirror_gasket_proxy_id("t1"),
            mirror_gasket_stem_proxy_id("t1"),
            mirror_gasket_upper_proxy_id("t1"),
        ]
        .iter()
        .enumerate()
        {
            let p_center = proxy_center(&frame1.proxies[idx]);
            assert!((p_center.x - pin_at.x).abs() < 1e-3 && (p_center.y - pin_at.y).abs() < 1e-3);
            let m_proxy = frame1
                .proxies
                .iter()
                .find(|p| p.id == *id)
                .expect("mirror proxy");
            let m_center = proxy_center(m_proxy);
            assert!(
                (m_center.x - expected_mirror.x).abs() < 1e-3
                    && (m_center.y - expected_mirror.y).abs() < 1e-3
            );
            assert!(
                frame1
                    .highlights
                    .iter()
                    .any(|h| h.id == *id && h.severity == HighlightSeverity::Red)
            );
        }
        for compiled in [
            "gasket:g2:tadpole",
            "gasket:g2:tadpole-stem",
            "gasket:g2:tadpole-upper",
        ] {
            assert!(
                frame1
                    .highlights
                    .iter()
                    .any(|h| h.id == compiled && h.severity == HighlightSeverity::Red)
            );
        }

        let (frame2, _) = build_placement_live_frame(
            &mut cache,
            &[tadpole_eval(v(12.0, 31.25), Some(v(12.0, 31.25)))],
            Some(mirror),
            &refs,
            Some("t1"),
        );
        assert_eq!(frame2.proxies.len(), 6);
        for (a, b) in frame1.proxies.iter().zip(&frame2.proxies) {
            assert!(Rc::ptr_eq(&a.mesh.positions, &b.mesh.positions), "{}", a.id);
        }
        assert_eq!(frame2.ids.len(), 6);
        assert_eq!(frame2.matrices.len(), 6 * 16);
        for matrix in frame2.matrices[..3 * 16].chunks(16) {
            assert!((f64::from(matrix[12]) - 2.0).abs() < 1e-5);
            assert!((f64::from(matrix[13]) + 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn magnet_pocket_and_magnetic_rail_build_opposed_proxies_mirror_and_reuse_buffers() {
        use boardstudio_model::model::MagneticRailEndCap;
        use boardstudio_web_ui_shared::viewport_3d::HalfSceneIdentity;

        let mut cache = PlacementLiveCache::default();
        let refs = BTreeMap::new();
        let mirror = HalfSceneIdentity::mirror_x_pose("right", "board", 50.0, 0.0, 0.0).transform;

        // 1. Discrete MagnetPocket: opposed lower/upper cylinders without screw bore.
        let pocket = MagnetPocketGeometry {
            mount_id: "mag-1".into(),
            board_id: "board".into(),
            at: v(12.0, 8.0),
            pocket_radius: 1.6,
            land_radius: 2.8,
            lower_z_band: (-1.1, 1.0),
            upper_z_band: (1.0, 3.1),
            land_z_band: Some((-3.0, 1.0)),
        };
        let pocket_eval = PlacementEvaluation {
            item_id: "mag-1".into(),
            geometry: Some(PlacementGeometry::MagnetPocket(pocket.clone())),
            obstacles: vec![PlacementObstacle {
                blocker_id: "port-usb".into(),
                kind: PlacementObstacleKind::PortOpening,
                label: "USB-C opening".into(),
                deficit_mm: 0.4,
                near: false,
                marker_pose: MarkerPose {
                    at: pocket.at,
                    z: 1.0,
                },
            }],
            mirrored: Some(PlacementGeometry::MagnetPocket(pocket.clone())),
        };
        let (frame1, _) = build_placement_live_frame(
            &mut cache,
            std::slice::from_ref(&pocket_eval),
            Some(mirror),
            &refs,
            Some("mag-1"),
        );
        assert_eq!(frame1.proxies.len(), 4);
        let lower_p = frame1
            .proxies
            .iter()
            .find(|p| p.id == mag_pocket_lower_proxy_id("mag-1"))
            .unwrap();
        let upper_p = frame1
            .proxies
            .iter()
            .find(|p| p.id == mag_pocket_upper_proxy_id("mag-1"))
            .unwrap();
        assert!(
            lower_p.mesh.lines.is_none(),
            "magnet pocket must not draw screw bore"
        );
        assert!(
            upper_p.mesh.lines.is_none(),
            "magnet pocket must not draw screw bore"
        );
        assert_eq!(
            lower_p.mesh.explosion_group.as_deref(),
            Some(ExplosionGroup::BottomShell.as_str())
        );
        assert_eq!(
            upper_p.mesh.explosion_group.as_deref(),
            Some(ExplosionGroup::TopShell.as_str())
        );
        let mirror_p = frame1
            .proxies
            .iter()
            .find(|p| p.id == mirror_mag_pocket_lower_proxy_id("mag-1"))
            .unwrap();
        let expected_mirror_at = transform_point_2d(&mirror, pocket.at);
        let mirror_center = proxy_center(mirror_p);
        assert!((mirror_center.x - expected_mirror_at.x).abs() < 1e-3);
        assert!((mirror_center.y - expected_mirror_at.y).abs() < 1e-3);
        assert!(frame1.highlights.iter().any(|h| {
            h.id == mirror_mag_pocket_upper_proxy_id("mag-1")
                && h.severity == HighlightSeverity::Red
        }));

        // Translation drag reuses GPU buffers.
        let mut pocket_moved = pocket_eval;
        if let Some(PlacementGeometry::MagnetPocket(ref mut p)) = pocket_moved.geometry {
            p.at.x += 2.5;
        }
        if let Some(PlacementGeometry::MagnetPocket(ref mut p)) = pocket_moved.mirrored {
            p.at.x += 2.5;
        }
        let (frame2, _) = build_placement_live_frame(
            &mut cache,
            &[pocket_moved],
            Some(mirror),
            &refs,
            Some("mag-1"),
        );
        for (a, b) in frame1.proxies.iter().zip(&frame2.proxies) {
            assert!(Rc::ptr_eq(&a.mesh.positions, &b.mesh.positions));
        }
        assert_eq!(frame2.ids.len(), 4);

        // 2. MagneticRail (Bar with rounded stadium lower vs square upper, and DiscArray).
        cache.clear();
        let rounded_stadium: Vec<Vec2> = (0..16)
            .map(|i| {
                let angle = std::f64::consts::TAU * (i as f64) / 16.0;
                v(30.0 + 1.6 * angle.cos(), 63.6 + 1.6 * angle.sin())
            })
            .collect();
        let square_rect = vec![v(20.0, 62.0), v(40.0, 62.0), v(40.0, 65.2), v(20.0, 65.2)];
        let bar_rail = MagneticRailGeometry {
            rail_id: "rail-bar".into(),
            board_id: "board".into(),
            profile: MagneticRailProfile::Bar {
                end_cap: MagneticRailEndCap::Auto,
            },
            at: v(30.0, 60.0),
            channel_center: v(30.0, 63.6),
            tangent: v(1.0, 0.0),
            normal: v(0.0, 1.0),
            length: 20.0,
            channel_width: 3.2,
            pocket_depth: 2.1,
            land_width: 5.2,
            channel_footprint: rounded_stadium,
            upper_channel_footprint: Some(square_rect.clone()),
            land_footprint: vec![v(19.0, 60.0), v(41.0, 60.0), v(41.0, 66.2), v(19.0, 66.2)],
            disc_centers: Vec::new(),
            lower_z_band: (-1.1, 1.0),
            upper_z_band: (1.0, 3.1),
            land_z_band: (-3.0, 1.0),
        };
        let disc_rail = MagneticRailGeometry {
            rail_id: "rail-disc".into(),
            profile: MagneticRailProfile::DiscArray { spacing_mm: 6.0 },
            channel_footprint: square_rect,
            upper_channel_footprint: None,
            disc_centers: vec![v(24.0, 63.6), v(30.0, 63.6), v(36.0, 63.6)],
            ..bar_rail.clone()
        };
        let rail_evals = vec![
            PlacementEvaluation {
                item_id: "rail-bar".into(),
                geometry: Some(PlacementGeometry::MagneticRail(bar_rail.clone())),
                obstacles: vec![PlacementObstacle {
                    blocker_id: "step-lip".into(),
                    kind: PlacementObstacleKind::StepLip,
                    label: "alignment step lip".into(),
                    deficit_mm: -0.15,
                    near: true,
                    marker_pose: MarkerPose {
                        at: bar_rail.channel_center,
                        z: 1.0,
                    },
                }],
                mirrored: Some(PlacementGeometry::MagneticRail(bar_rail)),
            },
            PlacementEvaluation {
                item_id: "rail-disc".into(),
                geometry: Some(PlacementGeometry::MagneticRail(disc_rail.clone())),
                obstacles: vec![],
                mirrored: Some(PlacementGeometry::MagneticRail(disc_rail)),
            },
        ];
        let (rframe1, _) = build_placement_live_frame(
            &mut cache,
            &rail_evals,
            Some(mirror),
            &refs,
            Some("rail-bar"),
        );
        // Bar: 2 primary + 2 mirror = 4; DiscArray: 3 primary (land+lower+upper) + 3 mirror = 6 -> 10 proxies.
        assert_eq!(rframe1.proxies.len(), 10);
        let bar_lower = rframe1
            .proxies
            .iter()
            .find(|p| p.id == mag_rail_lower_proxy_id("rail-bar"))
            .unwrap();
        let bar_upper = rframe1
            .proxies
            .iter()
            .find(|p| p.id == mag_rail_upper_proxy_id("rail-bar"))
            .unwrap();
        assert_ne!(
            bar_lower.mesh.positions.len(),
            bar_upper.mesh.positions.len(),
            "lower rounded stadium and upper square box keep distinct tessellations"
        );
        assert_eq!(
            bar_lower.mesh.explosion_group.as_deref(),
            Some(ExplosionGroup::BottomShell.as_str())
        );
        assert_eq!(
            bar_upper.mesh.explosion_group.as_deref(),
            Some(ExplosionGroup::TopShell.as_str())
        );
        let disc_land = rframe1
            .proxies
            .iter()
            .find(|p| p.id == mag_rail_land_proxy_id("rail-disc"))
            .unwrap();
        assert_eq!(
            disc_land.mesh.explosion_group.as_deref(),
            Some(ExplosionGroup::BottomShell.as_str())
        );
        assert!(rframe1.highlights.iter().any(|h| {
            h.id == mag_rail_lower_proxy_id("rail-bar") && h.severity == HighlightSeverity::Amber
        }));

        // Rigid2d move reuses GPU buffers while updating pose matrices.
        let mut rail_moved = rail_evals;
        if let Some(PlacementGeometry::MagneticRail(ref mut r)) = rail_moved[0].geometry {
            r.channel_center.x += 5.0;
        }
        if let Some(PlacementGeometry::MagneticRail(ref mut r)) = rail_moved[0].mirrored {
            r.channel_center.x += 5.0;
        }
        let (rframe2, _) = build_placement_live_frame(
            &mut cache,
            &rail_moved,
            Some(mirror),
            &refs,
            Some("rail-bar"),
        );
        for (a, b) in rframe1.proxies.iter().zip(&rframe2.proxies) {
            assert!(Rc::ptr_eq(&a.mesh.positions, &b.mesh.positions), "{}", a.id);
        }
        assert!(rframe2.ids.contains(&mag_rail_lower_proxy_id("rail-bar")));
        assert!(
            rframe2
                .ids
                .contains(&mirror_mag_rail_upper_proxy_id("rail-bar"))
        );

        // Cache hit path performs zero mesh extrusion rebuilds across drags, and
        // asymmetric partner feature ids keep primary eval.item_id proxy/tint alignment.
        cache.rebuild_calls = 0;
        let mut rail_moved_again = rail_moved;
        if let Some(PlacementGeometry::MagneticRail(ref mut r)) = rail_moved_again[0].geometry {
            r.channel_center.x += 2.0;
        }
        if let Some(PlacementGeometry::MagneticRail(ref mut r)) = rail_moved_again[0].mirrored {
            r.channel_center.x += 2.0;
        }
        let (rframe3, _) = build_placement_live_frame(
            &mut cache,
            &rail_moved_again,
            Some(mirror),
            &refs,
            Some("rail-bar"),
        );
        assert_eq!(
            cache.rebuild_calls, 0,
            "cache hit drag frame must not build meshes"
        );
        for (a, b) in rframe1.proxies.iter().zip(&rframe3.proxies) {
            assert!(Rc::ptr_eq(&a.mesh.positions, &b.mesh.positions));
        }

        cache.clear();
        cache.rebuild_calls = 0;
        let mut asym_eval = rail_moved_again[0].clone();
        if let Some(PlacementGeometry::MagneticRail(ref mut partner_geom)) = asym_eval.mirrored {
            partner_geom.rail_id = "partner-rail-renamed".into();
        }
        let (asym_frame1, _) = build_placement_live_frame(
            &mut cache,
            std::slice::from_ref(&asym_eval),
            Some(mirror),
            &refs,
            Some("rail-bar"),
        );
        assert_eq!(cache.rebuild_calls, 2);
        assert!(
            asym_frame1
                .highlights
                .iter()
                .any(|h| h.id == mirror_mag_rail_lower_proxy_id("rail-bar")
                    && h.severity == HighlightSeverity::Amber)
        );
        cache.rebuild_calls = 0;
        let (asym_frame2, _) = build_placement_live_frame(
            &mut cache,
            &[asym_eval],
            Some(mirror),
            &refs,
            Some("rail-bar"),
        );
        assert_eq!(cache.rebuild_calls, 0);
        for (a, b) in asym_frame1.proxies.iter().zip(&asym_frame2.proxies) {
            assert!(Rc::ptr_eq(&a.mesh.positions, &b.mesh.positions));
        }
    }

    fn bore_spec_key(bore: &ScrewBoreGeometry) -> ProxyShapeKey {
        let geometry = PlacementGeometry::ScrewBore(bore.clone());
        lower_hardware_proxies("m1", &geometry, false)
            .remove(0)
            .shape_key
    }

    #[test]
    fn proxy_shape_key_ignores_position_and_tracks_size() {
        use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::ScrewThread;
        let bore = ScrewBoreGeometry {
            mount_id: "m1".into(),
            board_id: "board".into(),
            collection: Collection::Suspension,
            thread: ScrewThread::M2,
            at: v(20.0, 20.0),
            bore_radius: 1.1,
            outer_radius: 2.25,
            z_band: (-2.0, 2.0),
        };
        let moved = ScrewBoreGeometry {
            at: v(31.0, 7.0),
            ..bore.clone()
        };
        assert_eq!(bore_spec_key(&bore), bore_spec_key(&moved));
        let resized = ScrewBoreGeometry {
            outer_radius: 2.5,
            ..bore.clone()
        };
        assert_ne!(bore_spec_key(&bore), bore_spec_key(&resized));
    }

    fn battery_eval(at: Vec2, angle_deg: f64, size_x: f64) -> PlacementEvaluation {
        let (sin, cos) = angle_deg.to_radians().sin_cos();
        let battery = MechanicalBattery {
            cable_width: None,
            size: Vec3 {
                x: size_x,
                y: 20.0,
                z: 6.0,
            },
            at,
            cable_exit: v(at.x + 17.0 * cos, at.y + 17.0 * sin),
            angle_deg,
            recess_in_wedge: true,
            follow_underside: false,
            preset: None,
        };
        PlacementEvaluation {
            item_id: "battery".into(),
            geometry: Some(PlacementGeometry::Battery(BatteryProxyGeometry {
                board_id: "board".into(),
                battery,
                footprint: vec![],
                z_band: (-7.6, -1.6),
                pose: None,
            })),
            obstacles: vec![],
            mirrored: None,
        }
    }

    #[test]
    fn battery_moves_and_yaws_by_pose_and_rebuilds_on_resize() {
        let mut cache = PlacementLiveCache::default();
        let refs = BTreeMap::new();
        let mut frame = |eval: PlacementEvaluation| {
            build_placement_live_frame(&mut cache, &[eval], None, &refs, None).0
        };
        let start = frame(battery_eval(v(50.0, 50.0), 0.0, 30.0));
        assert_eq!(start.proxies.len(), 1);
        assert_eq!(start.proxies[0].id, "live-proxy:battery");
        assert!(start.ids.is_empty(), "the authored pose needs no matrix");

        let turned = frame(battery_eval(v(60.0, 45.0), 90.0, 30.0));
        assert!(Rc::ptr_eq(
            &start.proxies[0].mesh.positions,
            &turned.proxies[0].mesh.positions
        ));
        assert_eq!(turned.ids, ["live-proxy:battery"]);
        // The cell centre (50, 50) lands on (60, 45) after the quarter turn.
        let m = &turned.matrices;
        assert!((m[0] * 50.0 + m[4] * 50.0 + m[12] - 60.0).abs() < 1e-4);
        assert!((m[1] * 50.0 + m[5] * 50.0 + m[13] - 45.0).abs() < 1e-4);

        let resized = frame(battery_eval(v(60.0, 45.0), 90.0, 40.0));
        assert!(!Rc::ptr_eq(
            &start.proxies[0].mesh.positions,
            &resized.proxies[0].mesh.positions
        ));
    }

    #[test]
    fn rigid_3d_delta_carries_the_authored_frame_onto_the_new_one() {
        let axis = |x, y, z| Vec3 { x, y, z };
        let from = Pose3 {
            origin: axis(1.0, 2.0, 3.0),
            x_axis: axis(1.0, 0.0, 0.0),
            y_axis: axis(0.0, 1.0, 0.0),
            z_axis: axis(0.0, 0.0, 1.0),
        };
        let to = Pose3 {
            origin: axis(10.0, 20.0, 30.0),
            x_axis: axis(0.0, 1.0, 0.0),
            y_axis: axis(0.0, 0.0, 1.0),
            z_axis: axis(1.0, 0.0, 0.0),
        };
        let m = rigid_3d_delta_matrix(from, to);
        let apply = |p: [f32; 3]| -> [f32; 3] {
            std::array::from_fn(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r])
        };
        assert_eq!(apply([1.0, 2.0, 3.0]), [10.0, 20.0, 30.0]);
        // One unit along the authored x axis lands one unit along the new one.
        assert_eq!(apply([2.0, 2.0, 3.0]), [10.0, 21.0, 30.0]);
        assert!(
            pose_delta(
                CachedProxyPose::Rigid3d(from),
                CachedProxyPose::Rigid3d(from)
            )
            .is_none()
        );
    }
}
