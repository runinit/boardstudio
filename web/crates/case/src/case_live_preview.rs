//! Live proxies for a [`PlacementDraft`](boardstudio_core_mechanical::mechanical::live_interference::placement_draft::PlacementDraft):
//! each evaluated item lowers to [`HardwareProxySpec`]s, and a proxy's mesh is
//! built only when its `(proxy_id, shape_key)` is not cached. Frames otherwise
//! carry the cached `Rc` mesh buffers plus a pose matrix, so the renderer
//! reuses the GPU upload. No CAD job, document clone, or debounce sits on the
//! path.

use crate::battery_height_map_overlay::{
    BatteryHeightMapKey, BatteryHeightMapOverlayState, build_height_map_proxy,
};
use crate::case_viewport::PlacementDraftSession;
use crate::draft_mesh::{boss_cylinder_proxy, convex_prism_proxy, oriented_box_proxy};
use crate::placement_types::{BatteryPlacementCandidatePreview, BatteryProposalState};
use boardstudio_core_mechanical::mechanical::change::MountCollection as Collection;
use boardstudio_core_mechanical::mechanical::live_interference::battery_section::BatteryVerticalSection;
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
const PROPOSAL_GHOST_COLOR: [f32; 4] = [0.18, 0.72, 0.88, 1.0];
const SECTION_CUT_RGB: [f32; 3] = [0.22, 0.65, 0.96];
const PROPOSAL_PROXY_ID: &str = "live-proxy:battery-proposal";
const SECTION_CUT_PROXY_ID: &str = "live-proxy:battery-section-cut";

/// The single projected callout the viewport shows for the worst hit.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LiveCallout {
    pub text: String,
    pub at: Vec2,
    pub z: f64,
    pub red: bool,
}

pub(crate) fn format_obstacle_summary(obstacle: &PlacementObstacle) -> String {
    if obstacle.qualitative {
        let label = obstacle.label.trim();
        if label.is_empty() {
            return "Blocked".to_owned();
        }
        return label.to_owned();
    }
    format_blocked_obstacle(
        obstacle.kind,
        &obstacle.blocker_id,
        Some(&obstacle.label),
        obstacle.deficit_mm,
    )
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
        (PlacementObstacleKind::CaseExterior, "max-height") => {
            let excess_txt =
                boardstudio_core_mechanical::mechanical::battery_fit::format_excess_mm(depth);
            match label {
                Some(label) => format!("{label} (+{excess_txt} mm)"),
                None => format!("Exceeds height limit (+{excess_txt} mm)"),
            }
        }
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

pub(crate) fn proxy_id(kind: &str, id: &str, suffix: Option<&str>, mirrored: bool) -> String {
    let mirror = if mirrored { "mirror:" } else { "" };
    match suffix {
        Some(s) => format!("live-proxy:{mirror}{kind}:{id}:{s}"),
        None => format!("live-proxy:{mirror}{kind}:{id}"),
    }
}

pub(crate) fn mount_proxy_id_for(collection: Collection, mount_id: &str, mirrored: bool) -> String {
    let name = match collection {
        Collection::Suspension => "suspension",
        Collection::Closure => "closure",
    };
    let mirror = if mirrored { "mirror:" } else { "" };
    format!("live-proxy:{mirror}mount:{name}/{mount_id}")
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum CachedProxyPose {
    Translation(Vec2),
    Rigid2d(Pose2),
    Rigid3d(Pose3),
}

/// Everything that changes a proxy's mesh other than where it sits, so a moved
/// part is posed and a resized one rebuilt. Lengths are quantised to 0.1 µm so
/// rounding in a rotated frame does not rebuild. Positional: dimensions, then
/// z bands, then discriminants.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum ProxyShapeKey {
    ScrewBore(u64, u64, u64, u64),
    GasketBox(u64, u64, u64, u64, bool),
    TadpolePart(u8, u64, u64, u64),
    MagnetPocket(u8, u64, u64, u64),
    MagneticRailBar(u8, i8, usize, u64, u64, u64, u64),
    MagneticRailDiscs(u8, i8, usize, u64, u64, u64, u64, u64),
    MagneticRailLand(i8, u64, u64, u64, u64, u64),
    Battery(u64, u64, u64, u64, u64, Option<u64>),
}

fn bits(value: f64) -> u64 {
    // Adding zero folds -0.0 into 0.0.
    ((value * 1e4).round() / 1e4 + 0.0).to_bits()
}

/// What a proxy looks like at its current pose.
enum ProxyPrimitive<'a> {
    Cylinder(Vec2, f64, Option<f64>, (f64, f64)),
    OrientedBox(Vec2, Vec2, f64, f64, (f64, f64)),
    ExtrudedRing(&'a [Vec2], (f64, f64)),
    DiscArray(&'a [Vec2], f64, (f64, f64)),
    BatteryAssembly(&'a MechanicalBattery, f32, Option<Pose3>),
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
            ProxyPrimitive::Cylinder(center, radius, hole, band) => {
                boss_cylinder_proxy(id, center, radius, band, hole)?
            }
            ProxyPrimitive::OrientedBox(center, tangent, len, wid, band) => {
                oriented_box_proxy(id, center, tangent, len, wid, band)?
            }
            ProxyPrimitive::ExtrudedRing(ring, z_band) => {
                let (low, high) = z_band;
                if !low.is_finite() || !high.is_finite() || high <= low {
                    return None;
                }
                convex_prism_proxy(id, ring, z_band)?
            }
            ProxyPrimitive::DiscArray(centers, radius, z_band) => {
                let (mut positions, mut normals) = (Vec::new(), Vec::new());
                for &center in centers {
                    let disc = boss_cylinder_proxy(id, center, radius, z_band, None)?;
                    positions.extend_from_slice(&disc.positions);
                    normals.extend_from_slice(&disc.normals);
                }
                triangle_entry(id, positions, normals)
            }
            // The battery body keeps its own id and explosion group.
            ProxyPrimitive::BatteryAssembly(battery, z_center, pose) => {
                return build_battery_mesh(battery, z_center, pose, BATTERY_POUCH_COLOR);
            }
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
    match geometry {
        PlacementGeometry::ScrewBore(bore) => {
            let radius = bore.outer_radius.max(bore.bore_radius);
            let hole = (bore.bore_radius > 0.0 && bore.bore_radius < radius - 1e-5)
                .then_some(bore.bore_radius);
            vec![HardwareProxySpec {
                proxy_id: mount_proxy_id_for(bore.collection, item_id, mirrored),
                layer_id: None,
                shape_key: ProxyShapeKey::ScrewBore(
                    bits(radius),
                    bits(hole.unwrap_or(0.0)),
                    bits(bore.z_band.0),
                    bits(bore.z_band.1),
                ),
                pose: CachedProxyPose::Translation(bore.at),
                explosion_group: Some(ExplosionGroup::BottomShell),
                primitive: ProxyPrimitive::Cylinder(bore.at, radius, hole, bore.z_band),
            }]
        }
        PlacementGeometry::GasketSolid(solid) => {
            let lower_id = proxy_id("gasket", item_id, None, mirrored);
            let upper_id = proxy_id("gasket", item_id, Some("upper"), mirrored);
            if let Some(pin) = &solid.tadpole {
                // Lower bulb, stem through the carrier hole, upper bulb.
                let stem_id = proxy_id("gasket", item_id, Some("stem"), mirrored);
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
                        shape_key: ProxyShapeKey::TadpolePart(
                            part,
                            bits(radius),
                            bits(band.0),
                            bits(band.1),
                        ),
                        pose: CachedProxyPose::Translation(pin.pin_at),
                        explosion_group: Some(group),
                        primitive: ProxyPrimitive::Cylinder(pin.pin_at, radius, None, band),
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
                    shape_key: ProxyShapeKey::GasketBox(
                        bits(solid.length),
                        bits(solid.width),
                        bits(band.0),
                        bits(band.1),
                        upper,
                    ),
                    pose,
                    explosion_group: Some(group),
                    primitive: ProxyPrimitive::OrientedBox(
                        center,
                        solid.tangent,
                        solid.length,
                        solid.width,
                        band,
                    ),
                })
            })
            .collect()
        }
        PlacementGeometry::MagnetPocket(pocket) => [
            (
                proxy_id("mag-pocket", item_id, Some("lower"), mirrored),
                pocket.lower_z_band,
                ExplosionGroup::BottomShell,
            ),
            (
                proxy_id("mag-pocket", item_id, Some("upper"), mirrored),
                pocket.upper_z_band,
                ExplosionGroup::TopShell,
            ),
        ]
        .into_iter()
        .zip(0u8..)
        .map(|((proxy_id, band, group), side)| HardwareProxySpec {
            proxy_id,
            layer_id: None,
            shape_key: ProxyShapeKey::MagnetPocket(
                side,
                bits(pocket.pocket_radius),
                bits(band.0),
                bits(band.1),
            ),
            pose: CachedProxyPose::Translation(pocket.at),
            explosion_group: Some(group),
            primitive: ProxyPrimitive::Cylinder(pocket.at, pocket.pocket_radius, None, band),
        })
        .collect(),
        PlacementGeometry::MagneticRail(rail) => lower_rail_proxies(
            rail,
            [
                proxy_id("mag-rail", item_id, Some("lower"), mirrored),
                proxy_id("mag-rail", item_id, Some("upper"), mirrored),
                proxy_id("mag-rail", item_id, Some("land"), mirrored),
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
                shape_key: ProxyShapeKey::Battery(
                    bits(battery.size.x),
                    bits(battery.size.y),
                    bits(battery.size.z),
                    bits(dx * cos + dy * sin),
                    bits(dy * cos - dx * sin),
                    cell.pose.is_none().then(|| bits(z_center)),
                ),
                pose: cell.pose.map_or(
                    CachedProxyPose::Rigid2d(Pose2 {
                        at: battery.at,
                        rotation: battery.angle_deg,
                    }),
                    CachedProxyPose::Rigid3d,
                ),
                explosion_group: None,
                primitive: ProxyPrimitive::BatteryAssembly(battery, z_center as f32, cell.pose),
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
                let key = ProxyShapeKey::MagneticRailBar(
                    side,
                    handed,
                    ring.len(),
                    bits(rail.length),
                    bits(rail.channel_width),
                    bits(band.0),
                    bits(band.1),
                );
                spec(
                    proxy_id,
                    key,
                    group,
                    ProxyPrimitive::ExtrudedRing(ring, band),
                )
            })
            .collect()
        }
        MagneticRailProfile::DiscArray { spacing_mm } => {
            let channel_offset = (rail.channel_center.x - rail.at.x) * rail.normal.x
                + (rail.channel_center.y - rail.at.y) * rail.normal.y;
            let land = spec(
                land_id,
                ProxyShapeKey::MagneticRailLand(
                    handed,
                    bits(channel_offset),
                    bits(rail.length),
                    bits(rail.land_width),
                    bits(rail.land_z_band.0),
                    bits(rail.land_z_band.1),
                ),
                ExplosionGroup::BottomShell,
                ProxyPrimitive::ExtrudedRing(&rail.land_footprint, rail.land_z_band),
            );
            let discs = [
                (lower_id, rail.lower_z_band, ExplosionGroup::BottomShell),
                (upper_id, rail.upper_z_band, ExplosionGroup::TopShell),
            ]
            .into_iter()
            .zip(0u8..)
            .map(|((proxy_id, band, group), side)| {
                let key = ProxyShapeKey::MagneticRailDiscs(
                    side,
                    handed,
                    rail.disc_centers.len(),
                    bits(spacing_mm),
                    bits(rail.length),
                    bits(rail.channel_width),
                    bits(band.0),
                    bits(band.1),
                );
                let primitive = if rail.disc_centers.is_empty() {
                    ProxyPrimitive::ExtrudedRing(&rail.channel_footprint, band)
                } else {
                    ProxyPrimitive::DiscArray(&rail.disc_centers, rail.channel_width / 2.0, band)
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
    floor_guide: Option<FloorGuide>,
    height_map_proxy: Option<HeightMapProxyCache>,
    #[cfg(test)]
    pub(crate) rebuild_calls: usize,
}

struct HeightMapProxyCache {
    key: BatteryHeightMapKey,
    cell_count: usize,
    completed: usize,
    complete: bool,
    z_mm: f64,
    proxy: LiveProxy,
}

const FLOOR_GUIDE: &str = "live-proxy:battery-floor-guide";

struct FloorGuide {
    origin: Vec2,
    outline: Vec<(u64, u64)>,
    floor_z: f64,
    mesh: SceneMeshEntry,
}

impl PlacementLiveCache {
    fn update_floor_guide(
        &mut self,
        ring: &[Vec2],
        floor_z: f64,
        buffers: &mut LivePreviewBuffers,
    ) {
        let Some(&origin) = ring.first() else {
            self.floor_guide = None;
            return;
        };
        let outline: Vec<_> = ring
            .iter()
            .map(|p| (bits(p.x - origin.x), bits(p.y - origin.y)))
            .collect();
        if self
            .floor_guide
            .as_ref()
            .is_none_or(|guide| guide.outline != outline)
        {
            self.floor_guide = convex_prism_proxy(FLOOR_GUIDE, ring, (floor_z - 0.15, floor_z))
                .map(|mut mesh| {
                    mesh.color = Some("#36C98F".into());
                    FloorGuide {
                        origin,
                        outline,
                        floor_z,
                        mesh,
                    }
                });
        }
        if let Some(guide) = &self.floor_guide {
            buffers.proxies.push(LiveProxy {
                id: FLOOR_GUIDE.into(),
                mesh: guide.mesh.clone(),
            });
            if guide.origin != origin || guide.floor_z != floor_z {
                let mut matrix = live_translation_matrix(guide.origin, origin);
                matrix[14] = (floor_z - guide.floor_z) as f32;
                push_live_pose(buffers, FLOOR_GUIDE, matrix);
            }
        }
    }

    fn update_height_map_proxy(
        &mut self,
        session: &PlacementDraftSession,
        fit: Option<&boardstudio_core_mechanical::mechanical::battery_fit::BatteryFitResult>,
        height_map: Option<&BatteryHeightMapOverlayState>,
        buffers: &mut LivePreviewBuffers,
    ) {
        let Some(overlay) = height_map.filter(|m| m.enabled && !m.cells.is_empty()) else {
            self.height_map_proxy = None;
            return;
        };
        let Some(key) = overlay.key.as_ref() else {
            self.height_map_proxy = None;
            return;
        };
        let Some(target_z) = fit
            .filter(|f| f.floor_z.is_finite() && f.physical_z_band.0.is_finite())
            .map(|f| (f.floor_z + 0.08).min(f.physical_z_band.0 - 0.05))
            .or_else(|| {
                session
                    .evaluator
                    .accepted_floor_z()
                    .filter(|z| z.is_finite())
                    .map(|z| z + 0.08)
            })
        else {
            return;
        };
        if let Some(cached) = self.height_map_proxy.as_ref()
            && cached.key == *key
            && cached.cell_count == overlay.cells.len()
            && cached.completed == overlay.completed
            && cached.complete == overlay.complete
        {
            buffers.proxies.push(cached.proxy.clone());
            if (target_z - cached.z_mm).abs() > 1e-6 {
                let mut matrix = live_translation_matrix(Vec2::default(), Vec2::default());
                matrix[14] = (target_z - cached.z_mm) as f32;
                push_live_pose(buffers, &cached.proxy.id, matrix);
            }
            return;
        }
        #[cfg(test)]
        {
            self.rebuild_calls += 1;
        }
        let Some(proxy) = build_height_map_proxy(&overlay.cells, target_z) else {
            self.height_map_proxy = None;
            return;
        };
        buffers.proxies.push(proxy.clone());
        self.height_map_proxy = Some(HeightMapProxyCache {
            key: key.clone(),
            cell_count: overlay.cells.len(),
            completed: overlay.completed,
            complete: overlay.complete,
            z_mm: target_z,
            proxy,
        });
    }

    pub(crate) fn add_battery_preview(
        &mut self,
        session: &PlacementDraftSession,
        selected: Option<&str>,
        height_map: Option<&BatteryHeightMapOverlayState>,
        buffers: &mut LivePreviewBuffers,
    ) -> Option<LiveCallout> {
        use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::BATTERY_ITEM_ID;
        let battery = session.evaluation_for(BATTERY_ITEM_ID);
        let fit = battery.and_then(|eval| eval.battery_fit.as_ref());
        if let Some(fit) = fit
            && session
                .evaluator
                .accepted_floor_z()
                .is_some_and(|z| fit.floor_z < z - 1e-3)
        {
            self.update_floor_guide(&fit.keepout_polygon, fit.floor_z, buffers);
        } else {
            self.floor_guide = None;
        }
        if session.stale.is_some() {
            self.height_map_proxy = None;
        } else {
            self.update_height_map_proxy(session, fit, height_map, buffers);
            if let BatteryProposalState::Candidate(preview) = &session.battery_proposal
                && let Some(ghost) = build_battery_proposal_proxy(preview)
            {
                buffers.proxies.push(ghost);
            }
            if session.battery_section_open
                && let Some(section) = session.battery_section.as_ref()
            {
                let z_mm = fit
                    .map(|f| f.physical_z_band.1 + 0.15)
                    .unwrap_or(section.battery_z_band.1 + 0.15);
                if let Some(ribbon) = build_section_cut_proxy(section, z_mm) {
                    buffers.proxies.push(ribbon);
                }
            }
        }
        if selected != Some(BATTERY_ITEM_ID) {
            return None;
        }
        let summary = crate::placement_types::BatteryPlacementSummary::project(
            &session.draft,
            &session.evaluations,
            session.evaluator.accepted_enclosure_height_mm(),
            &session.part_references,
            &session.config.architecture,
            session.stale.as_ref(),
        )?;
        let cell_at = session.draft.battery()?.at;
        let cell_top = battery
            .and_then(|eval| match eval.geometry.as_ref()? {
                PlacementGeometry::Battery(geom) => Some(geom.z_band.1),
                _ => None,
            })
            .or_else(|| fit.map(|f| f.physical_z_band.1))
            .unwrap_or(-1.6);
        if summary.blocked {
            let (at, z) = battery
                .and_then(|eval| eval.obstacles.iter().find(|o| !o.near))
                .map_or((cell_at, cell_top), |obs| {
                    (obs.marker_pose.at, obs.marker_pose.z)
                });
            return Some(LiveCallout {
                text: format!("\u{26a0} {}", summary.status_label),
                at,
                z,
                red: true,
            });
        }
        if summary.incomplete {
            return Some(LiveCallout {
                text: summary.status_label,
                at: cell_at,
                z: cell_top,
                red: false,
            });
        }
        let fit = fit?;
        let accepted = session.evaluator.accepted_enclosure_height_mm()?;
        let delta = fit.enclosure_height_mm - accepted;
        if delta.abs() >= 0.005 || (fit.recessed_in_wedge && !fit.limiting_obstacles.is_empty()) {
            Some(LiveCallout {
                text: summary.status_label,
                at: cell_at,
                z: fit.physical_z_band.1,
                red: false,
            })
        } else {
            None
        }
    }

    pub(crate) fn clear(&mut self) {
        self.mirror_transform = None;
        self.proxies.clear();
        self.floor_guide = None;
        self.height_map_proxy = None;
    }
}

/// Build an unhighlighted cyan ghost mesh for the previewed search candidate.
pub(crate) fn build_battery_proposal_proxy(
    preview: &BatteryPlacementCandidatePreview,
) -> Option<LiveProxy> {
    let (z0, z1) = preview.fit.physical_z_band;
    if !z0.is_finite() || !z1.is_finite() {
        return None;
    }
    let z_center = (0.5 * (z0 + z1)) as f32;
    let mut mesh = build_battery_mesh(
        &preview.battery,
        z_center,
        preview.fit.pose,
        PROPOSAL_GHOST_COLOR,
    )?;
    mesh.id = PROPOSAL_PROXY_ID.to_owned();
    Some(LiveProxy {
        id: PROPOSAL_PROXY_ID.to_owned(),
        mesh,
    })
}

struct ColoredQuadBuffers {
    positions: Vec<f32>,
    normals: Vec<f32>,
    colors: Vec<f32>,
}

impl ColoredQuadBuffers {
    fn with_capacity(vertices: usize) -> Self {
        Self {
            positions: Vec::with_capacity(vertices * 3),
            normals: Vec::with_capacity(vertices * 3),
            colors: Vec::with_capacity(vertices * 3),
        }
    }

    fn push_quad(&mut self, a: Vec2, b: Vec2, perp: Vec2, half_width: f64, z: f32, rgb: [f32; 3]) {
        let (ox, oy) = (perp.x * half_width, perp.y * half_width);
        let corners = [
            [(a.x - ox) as f32, (a.y - oy) as f32, z],
            [(b.x - ox) as f32, (b.y - oy) as f32, z],
            [(b.x + ox) as f32, (b.y + oy) as f32, z],
            [(a.x - ox) as f32, (a.y - oy) as f32, z],
            [(b.x + ox) as f32, (b.y + oy) as f32, z],
            [(a.x + ox) as f32, (a.y + oy) as f32, z],
        ];
        for vertex in corners {
            self.positions.extend_from_slice(&vertex);
            self.normals.extend_from_slice(&[0.0, 0.0, 1.0]);
            self.colors.extend_from_slice(&rgb);
        }
    }
}

/// Build a plan-view cut-plane indicator ribbon + perpendicular end ticks
/// visible only while the vertical section collapsible is expanded.
pub(crate) fn build_section_cut_proxy(
    section: &BatteryVerticalSection,
    z_mm: f64,
) -> Option<LiveProxy> {
    if !z_mm.is_finite()
        || !section.cut_line.start_s_mm.is_finite()
        || !section.cut_line.end_s_mm.is_finite()
        || !section.cut_line.origin.is_finite()
        || !section.cut_line.direction.is_finite()
    {
        return None;
    }
    let dir_len = section
        .cut_line
        .direction
        .x
        .hypot(section.cut_line.direction.y);
    if dir_len <= 1e-6 || (section.cut_line.end_s_mm - section.cut_line.start_s_mm).abs() <= 0.5 {
        return None;
    }
    let dir = Vec2 {
        x: section.cut_line.direction.x / dir_len,
        y: section.cut_line.direction.y / dir_len,
    };
    let perp = Vec2 {
        x: -dir.y,
        y: dir.x,
    };
    let origin = section.cut_line.origin;
    let p0 = Vec2 {
        x: origin.x + dir.x * section.cut_line.start_s_mm,
        y: origin.y + dir.y * section.cut_line.start_s_mm,
    };
    let p1 = Vec2 {
        x: origin.x + dir.x * section.cut_line.end_s_mm,
        y: origin.y + dir.y * section.cut_line.end_s_mm,
    };
    let z = z_mm as f32;
    let z_line = z + 0.01;
    let mut quads = ColoredQuadBuffers::with_capacity(18);
    // Main cut ribbon (0.35 mm wide).
    quads.push_quad(p0, p1, perp, 0.175, z, SECTION_CUT_RGB);
    // Two 2.5 mm perpendicular end ticks.
    for endpoint in [p0, p1] {
        let t0 = Vec2 {
            x: endpoint.x - perp.x * 1.25,
            y: endpoint.y - perp.y * 1.25,
        };
        let t1 = Vec2 {
            x: endpoint.x + perp.x * 1.25,
            y: endpoint.y + perp.y * 1.25,
        };
        quads.push_quad(t0, t1, dir, 0.15, z, SECTION_CUT_RGB);
    }
    let lines = vec![
        p0.x as f32,
        p0.y as f32,
        z_line,
        p1.x as f32,
        p1.y as f32,
        z_line,
        (p0.x - perp.x * 1.25) as f32,
        (p0.y - perp.y * 1.25) as f32,
        z_line,
        (p0.x + perp.x * 1.25) as f32,
        (p0.y + perp.y * 1.25) as f32,
        z_line,
        (p1.x - perp.x * 1.25) as f32,
        (p1.y - perp.y * 1.25) as f32,
        z_line,
        (p1.x + perp.x * 1.25) as f32,
        (p1.y + perp.y * 1.25) as f32,
        z_line,
    ];
    Some(LiveProxy {
        id: SECTION_CUT_PROXY_ID.to_owned(),
        mesh: SceneMeshEntry {
            id: SECTION_CUT_PROXY_ID.to_owned(),
            name: None,
            color: None,
            explosion_group: None,
            positions: quads.positions.into(),
            normals: quads.normals.into(),
            colors: Some(quads.colors.into()),
            lines: Some(lines.into()),
            edge_starts: None,
            edge_ends: None,
        },
    })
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

fn transform_points_2d(matrix: &[f64; 16], pts: &[Vec2]) -> Vec<Vec2> {
    pts.iter()
        .map(|pt| transform_point_2d(matrix, *pt))
        .collect()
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
                footprint: transform_points_2d(matrix, &solid.footprint),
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
                channel_footprint: transform_points_2d(matrix, &rail.channel_footprint),
                upper_channel_footprint: rail
                    .upper_channel_footprint
                    .as_deref()
                    .map(|pts| transform_points_2d(matrix, pts)),
                land_footprint: transform_points_2d(matrix, &rail.land_footprint),
                disc_centers: transform_points_2d(matrix, &rail.disc_centers),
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
                crate::mechanical_settings::gasket_lower_layer(raw),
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
    if !obstacle.near && obstacle.qualitative {
        format!("\u{26a0} {label}")
    } else if !obstacle.near
        && obstacle.kind == PlacementObstacleKind::CaseExterior
        && obstacle.blocker_id == "max-height"
    {
        let excess_txt = boardstudio_core_mechanical::mechanical::battery_fit::format_excess_mm(
            obstacle.deficit_mm,
        );
        format!("\u{26a0} +{excess_txt} mm \u{b7} {label}")
    } else if !obstacle.near {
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

/// Leave a little clearance above the active layer so its top face stays visible.
pub(crate) fn geometry_slice_z_mm(geometry: &PlacementGeometry) -> Option<f32> {
    let top = match geometry {
        PlacementGeometry::Battery(cell) => cell.z_band.1,
        PlacementGeometry::GasketSolid(solid) => solid.upper_z_band.unwrap_or(solid.z_band).1,
        PlacementGeometry::ScrewBore(bore) => bore.z_band.1,
        PlacementGeometry::MagnetPocket(pocket) => pocket.lower_z_band.1,
        PlacementGeometry::MagneticRail(rail) => rail.lower_z_band.1.max(rail.land_z_band.1),
    };
    let z = (top + 0.6) as f32;
    z.is_finite().then_some(z)
}

pub(crate) fn session_layer_slice_z_mm(
    session: &PlacementDraftSession,
    focus_item_id: Option<&str>,
) -> Option<f32> {
    let default_id;
    let id = match focus_item_id {
        Some(id) => id,
        None => {
            default_id = session.default_item_id_for_group(session.entry_edit_group)?;
            &default_id
        }
    };
    geometry_slice_z_mm(session.evaluation_for(id)?.geometry.as_ref()?)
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
    if let Some(focus) = focus_item_id {
        for (id, proxies) in item_proxy_ids {
            let tint = if id == focus {
                HighlightSeverity::Active
            } else {
                HighlightSeverity::Dim
            };
            for proxy in proxies {
                tints.entry(proxy).or_insert(tint);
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
#[path = "case_live_preview_tests.rs"]
mod tests;
