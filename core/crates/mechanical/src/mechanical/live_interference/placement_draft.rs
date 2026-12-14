//! Interactive hardware placement draft evaluation (Wave UI-4b).
//!
//! A [`PlacementDraft`] is the uncommitted set of mounts, magnetic closures,
//! gasket supports, and the battery cell the Case placement tool edits. [`PlacementEvaluator`] reuses the
//! live clearance snapshot (the compiler's exact keepout sequence) to return,
//! per pointer move, full-size 3D preview descriptors and obstacles attributed
//! to the exact obstructing part ("USB-C opening", "PCB", "controller", "plate
//! cutout", ...). Mount centres that the kernel's `case::prepare` would reject
//! ("lies inside a cutout hole" / "lies outside the case exterior") are
//! classified with the same wording via [`PlacementEvaluation::kernel_rejection`].
//!
//! Applying a draft lowers it to one ordered `MechanicalEdit` batch
//! ([`PlacementDraft::commit_edits`]) committed atomically by
//! [`commit_placement_draft`] or the engine's single
//! `EditOperation::ApplyMechanicalEdits` operation: one revision, one Undo.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::battery_section::{BatteryVerticalSection, project_battery_section};
use super::geometry::{evaluate, lower_peer, magnetic_target, peer_gaps, signed_gap};
use super::lowering::{
    battery_keepout_and_band, magnet_pocket_geometry, magnetic_rail_geometry, support_points,
    tadpole_pin_geometry, valid_band,
};
use super::types::{
    BLOCKER_CASE_HOLE, DragTarget, LiveBlockerKind, LiveClearanceSnapshot, LiveInterference,
    MarkerPose, case_wall_label, is_magnet_mount, magnetic_fit_label, magnetic_min_wall,
    mount_z_band_for_snapshot,
};
use crate::geometry2d::{add, inside_outline, point_ring_distance, points_bounds, scale};
use crate::mechanical::battery_fit::{
    BatteryBlockReason, BatteryFitContext, BatteryFitResult, BatteryObstacleQuery,
    ObstaclePurposeVisitor, ObstacleVisitor, format_mm_for_violation,
    obstacle_horizontal_clearance_mm, recessed_cnc_pocket_for_fit, solve_battery_fit,
};
use crate::mechanical::battery_height_map::{
    BatteryHeightMapJob, HeightMapResolution, HeightMapSampleKind, classify_fit,
};
use crate::mechanical::battery_search::{
    BatterySearchOptions, BatterySearchOutcome, BatterySearchStats, CandidateKey,
    battery_candidate_key, search_best_battery_placement_excluding,
};
use crate::mechanical::edit::{MechanicalIdentityLedger, apply_batch_with_ledger};
use crate::mechanical::features;
use crate::mechanical::gasket::{
    apply_rail_pose, clip_polygon_to_band, current_straight_rail_run, rail_channel_offset,
    straight_rail_runs, subtract_intervals,
};
use crate::mechanical::inputs::MechanicalInputs;
use crate::mechanical::keepouts::{KeepoutKind, mount_radius};
use crate::mechanical::pair;
use crate::mechanical::part_geometry::{
    battery_local_frame, effective_battery_envelope, mount_hits_battery_access,
    mount_hits_exact_ring, rotated_battery_exit,
};
use crate::model::*;
use boardstudio_contracts::polygon_contains;
use boardstudio_core_kernel::geometry::{exact_ring_contains, point_exact_ring_closest};
use boardstudio_model::mechanical::change::{
    BatteryChange, GasketSupportChange, MagneticRailChange, MechanicalChange, MechanicalEdit,
    MechanicalTarget, MountChange, MountCollection, PairChange,
};

/// Minimum spacing between two same-kind draft items, matching the live
/// evaluator's peer-mount gap (`move_case_mount`).
const PEER_GAP_MM: f64 = 0.5;

/// Draft id of the board's single battery cell. `MechanicalBattery` carries no
/// id of its own; this matches the live-interference `"battery"` target and
/// keepout owner and the 3D scene's `"battery"` body.
pub const BATTERY_ITEM_ID: &str = "battery";

/// Metric screw size implied by a mount's clearance hole, using the same
/// thresholds as the joint compiler's `screw_thread_diameter`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrewThread {
    M2,
    M2_5,
    M3,
}

impl ScrewThread {
    pub fn for_hole(hole_diameter: f64) -> Self {
        if hole_diameter <= 2.4 {
            Self::M2
        } else if hole_diameter <= 2.8 {
            Self::M2_5
        } else {
            Self::M3
        }
    }

    pub fn nominal_diameter(self) -> f64 {
        match self {
            Self::M2 => 2.0,
            Self::M2_5 => 2.5,
            Self::M3 => 3.0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::M2 => "M2",
            Self::M2_5 => "M2.5",
            Self::M3 => "M3",
        }
    }
}

/// One placeable item in a draft.
#[derive(Clone, Debug, PartialEq)]
pub enum PlacementItem {
    Mount {
        mount: Mount,
        collection: MountCollection,
    },
    GasketSupport {
        support: MechanicalGasketSupport,
    },
    MagneticRail {
        rail: ResolvedMagneticRail,
    },
    /// The board's battery cell; always pinned, never regenerated.
    Battery {
        battery: MechanicalBattery,
    },
}

impl PlacementItem {
    pub fn id(&self) -> &str {
        match self {
            Self::Mount { mount, .. } => &mount.id,
            Self::GasketSupport { support } => &support.id,
            Self::MagneticRail { rail } => &rail.id,
            Self::Battery { .. } => BATTERY_ITEM_ID,
        }
    }

    pub fn at(&self) -> Vec2 {
        match self {
            Self::Mount { mount, .. } => mount.at,
            Self::GasketSupport { support } => support.at,
            Self::MagneticRail { rail } => rail.at,
            Self::Battery { battery } => battery.at,
        }
    }

    fn drag_target(&self) -> DragTarget {
        match self {
            Self::Mount { mount, collection } => DragTarget::Mount {
                mount: mount.clone(),
                collection: *collection,
            },
            Self::GasketSupport { support } => DragTarget::GasketSupport {
                support: support.clone(),
            },
            Self::MagneticRail { rail } => DragTarget::MagneticRail { rail: rail.clone() },
            Self::Battery { battery } => DragTarget::Battery {
                battery: battery.clone(),
            },
        }
    }
}

/// A draft item and whether the user pinned its location.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacementCandidate {
    pub item: PlacementItem,
    pub pinned: bool,
}

/// Full-size screw bore for 3D preview: the clearance bore and the boss (or
/// bore, for plain holes) outer radius, spanning `z_band`.
#[derive(Clone, Debug, PartialEq)]
pub struct ScrewBoreGeometry {
    pub mount_id: String,
    pub board_id: String,
    pub collection: MountCollection,
    pub thread: ScrewThread,
    pub at: Vec2,
    pub bore_radius: f64,
    pub outer_radius: f64,
    pub z_band: (f64, f64),
}

/// Full-size gasket solid for 3D preview: the compiled pad footprint and its
/// lower (and, for upper-pad styles, upper) Z band.
#[derive(Clone, Debug, PartialEq)]
pub struct GasketSolidGeometry {
    pub support_id: String,
    pub board_id: String,
    pub at: Vec2,
    pub tangent: Vec2,
    pub normal: Vec2,
    pub length: f64,
    pub width: f64,
    pub footprint: Vec<Vec2>,
    pub z_band: (f64, f64),
    pub upper_z_band: Option<(f64, f64)>,
    /// Bulb + stem pin geometry for `GasketStyle::Tadpole`; `None` otherwise.
    pub tadpole: Option<TadpolePinGeometry>,
}

/// Tadpole pin for 3D preview: lower/upper bulbs (`z_band` / `upper_z_band`)
/// and the stem through the carrier hole, all centred on `pin_at`.
#[derive(Clone, Debug, PartialEq)]
pub struct TadpolePinGeometry {
    pub pin_at: Vec2,
    pub bulb_radius: f64,
    pub stem_radius: f64,
    pub stem_z_band: Option<(f64, f64)>,
    pub stem_explosion_group: ExplosionGroup,
}

/// Opposed blind circular pockets at the case seam.
#[derive(Clone, Debug, PartialEq)]
pub struct MagnetPocketGeometry {
    pub mount_id: String,
    pub board_id: String,
    pub at: Vec2,
    pub pocket_radius: f64,
    pub land_radius: f64,
    pub lower_z_band: (f64, f64),
    pub upper_z_band: (f64, f64),
    pub land_z_band: Option<(f64, f64)>,
}

/// Opposed bar channels or disc arrays and their supporting rail land.
#[derive(Clone, Debug, PartialEq)]
pub struct MagneticRailGeometry {
    pub rail_id: String,
    pub board_id: String,
    pub profile: MagneticRailProfile,
    pub at: Vec2,
    pub channel_center: Vec2,
    pub tangent: Vec2,
    pub normal: Vec2,
    pub length: f64,
    pub channel_width: f64,
    pub pocket_depth: f64,
    pub land_width: f64,
    /// Lower channel outline. For disc arrays this is their straight channel envelope.
    pub channel_footprint: Vec<Vec2>,
    /// Upper channel outline when its machining method uses different end caps.
    pub upper_channel_footprint: Option<Vec<Vec2>>,
    pub land_footprint: Vec<Vec2>,
    pub disc_centers: Vec<Vec2>,
    pub lower_z_band: (f64, f64),
    pub upper_z_band: (f64, f64),
    pub land_z_band: (f64, f64),
}

/// Full-size battery cell for 3D preview, built by the shared
/// `battery_mesh` builder from `battery` and `pose`.
#[derive(Clone, Debug, PartialEq)]
pub struct BatteryProxyGeometry {
    pub board_id: String,
    pub battery: MechanicalBattery,
    /// Plan-view cell envelope (tilt-projected when `pose` is `Some`).
    pub footprint: Vec<Vec2>,
    /// Flat cells hang `size.z` below the PCB bottom, as the live lowering
    /// tests them; sloped cells span their posed corners.
    pub z_band: (f64, f64),
    /// Exact sloped pose from `LivePlacementContext::battery_underside_plane` when
    /// `battery.recess_in_wedge && battery.follow_underside`; `None` for flat cells.
    pub pose: Option<Pose3>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlacementGeometry {
    ScrewBore(ScrewBoreGeometry),
    GasketSolid(GasketSolidGeometry),
    MagnetPocket(MagnetPocketGeometry),
    MagneticRail(MagneticRailGeometry),
    Battery(BatteryProxyGeometry),
}

impl PlacementGeometry {
    /// XY footprint as `signed_gap` operands: polygon points or a circle.
    fn footprint(&self) -> (&[Vec2], Option<(Vec2, f64)>) {
        match self {
            Self::ScrewBore(bore) => (&[], Some((bore.at, bore.outer_radius))),
            Self::MagnetPocket(pocket) => (&[], Some((pocket.at, pocket.land_radius))),
            Self::MagneticRail(rail) => (&rail.land_footprint, None),
            Self::GasketSolid(solid) => match &solid.tadpole {
                Some(pin) => (&[], Some((pin.pin_at, pin.bulb_radius))),
                None => (&solid.footprint, None),
            },
            Self::Battery(battery) => (&battery.footprint, None),
        }
    }

    fn z_band(&self) -> (f64, f64) {
        match self {
            Self::ScrewBore(bore) => bore.z_band,
            Self::GasketSolid(solid) => solid.z_band,
            Self::MagnetPocket(pocket) => (
                pocket.land_z_band.unwrap_or(pocket.lower_z_band).0,
                pocket.upper_z_band.1,
            ),
            Self::MagneticRail(rail) => (rail.land_z_band.0, rail.upper_z_band.1),
            Self::Battery(battery) => battery.z_band,
        }
    }
}

/// The exact kind of part obstructing a placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementObstacleKind {
    Switch,
    /// A switch cutout in the plate.
    PlateCutout,
    HotswapSocket,
    /// A controller (MCU) part body.
    Controller,
    Component,
    Stabilizer,
    Battery,
    /// A port access corridor or authored case opening (e.g. "USB-C opening").
    PortOpening,
    /// The PCB outline (closure screws must sit outside it).
    Pcb,
    /// An interior cutout hole (kernel: "lies inside a cutout hole").
    CutoutHole,
    /// Outside the case exterior (kernel: "lies outside the case exterior").
    CaseExterior,
    CaseWall,
    SiblingMount,
    SiblingGasket,
    SiblingMagneticRail,
    StepLip,
    MagneticFit,
    KeycapEnvelope,
}

/// One attributed obstruction of a placement candidate.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacementObstacle {
    /// Owning part, opening, mount, or support id (or a synthetic id such as
    /// `"pcb"`, `"case-wall"`, `"case-hole"`).
    pub blocker_id: String,
    pub kind: PlacementObstacleKind,
    /// Human name of the obstructing part, e.g. `"USB-C opening"`.
    pub label: String,
    /// Same sign convention as [`LiveInterference::deficit_mm`].
    pub deficit_mm: f64,
    /// Amber clearance shortfall rather than a red obstruction.
    pub near: bool,
    /// Non-measured structural failure (`ClosureReach`, `SandwichLayer`,
    /// `InvalidDatums`, containment fallbacks): UI must not render `deficit_mm`
    /// as a measured overlap distance.
    pub qualitative: bool,
    pub marker_pose: MarkerPose,
}

/// Evaluation of one draft item.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacementEvaluation {
    pub item_id: String,
    pub geometry: Option<PlacementGeometry>,
    /// Worst-first.
    pub obstacles: Vec<PlacementObstacle>,
    /// Preview geometry for the mirrored partner half, when one is configured.
    pub mirrored: Option<PlacementGeometry>,
    /// Solved battery fit for `PlacementItem::Battery`, when snapshot config is available.
    pub battery_fit: Option<BatteryFitResult>,
}

impl PlacementEvaluation {
    /// No red obstruction (amber shortfalls are allowed).
    pub fn is_clear(&self) -> bool {
        self.obstacles.iter().all(|obstacle| obstacle.near)
    }

    /// The `case::prepare` error this placement's mount centre would raise on
    /// body `body_id`, worded exactly like the kernel diagnostic.
    pub fn kernel_rejection(&self, body_id: &str) -> Option<String> {
        let Some(PlacementGeometry::ScrewBore(bore)) = &self.geometry else {
            return None;
        };
        let reason = self
            .obstacles
            .iter()
            .find_map(|obstacle| match obstacle.kind {
                PlacementObstacleKind::CutoutHole if !obstacle.near => Some("inside a cutout hole"),
                PlacementObstacleKind::CaseExterior => Some("outside the case exterior"),
                _ => None,
            })?;
        Some(format!(
            "Case body '{body_id}' mount '{}' lies {reason}",
            bore.mount_id
        ))
    }
}

/// Pair membership metadata for one feature on the active half.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MirrorFeatureLink {
    pub linked: bool,
    pub partner_feature_id: String,
}

/// The partner half of a mechanical mirror pair and the map into its frame.
#[derive(Clone, Debug, PartialEq)]
pub struct MirrorPartner {
    pub instance_id: String,
    pub mapping: Pose2,
    pub feature_links: BTreeMap<(MechanicalFeatureKind, String), MirrorFeatureLink>,
    /// Existing local-only features stored directly in the editing half's own
    /// configuration without a `pair.features` entry, matching persistence in
    /// `closures.rs` (only newly added features join the pair by default).
    pub local_only_features: BTreeSet<(MechanicalFeatureKind, String)>,
}

impl MirrorPartner {
    /// The partner of `instance_id` in the document's mirror pairs. For the
    /// second member the inverse map is returned: the pair map's linear part is
    /// an involution, so the inverse is `Pose2 { rotation, at: -L(at) }`.
    pub fn for_instance(document: &ProjectDoc, instance_id: &str) -> Option<Self> {
        let hardware = document.hardware.as_ref()?;
        let pair = hardware
            .pairs
            .iter()
            .find(|pair| pair.members.iter().any(|member| member == instance_id))?;
        let (other_id, mapping) = if pair.members[0] == instance_id {
            (pair.members[1].clone(), pair.mapping)
        } else {
            let at = pair::forward_vector(pair.mapping, pair.mapping.at);
            (
                pair.members[0].clone(),
                Pose2 {
                    at: Vec2 { x: -at.x, y: -at.y },
                    rotation: pair.mapping.rotation,
                },
            )
        };
        let mut feature_links = BTreeMap::new();
        for feature in &pair.features {
            let (Some(from_member), Some(other_member)) = (
                features::feature_member(feature, instance_id),
                features::feature_member(feature, &other_id),
            ) else {
                continue;
            };
            feature_links.insert(
                (feature.kind, from_member.feature_id.clone()),
                MirrorFeatureLink {
                    linked: from_member.state == MechanicalFeatureState::Linked
                        && other_member.state == MechanicalFeatureState::Linked,
                    partner_feature_id: other_member.feature_id.clone(),
                },
            );
        }
        let mut local_only_features = BTreeSet::new();
        if let Some(config) = hardware
            .instances
            .iter()
            .find(|inst| inst.id == instance_id)
            .and_then(|inst| inst.mechanical.as_ref())
        {
            let mut record_local = |kind: MechanicalFeatureKind, id: &str| {
                let key = (kind, id.to_owned());
                if !feature_links.contains_key(&key) {
                    local_only_features.insert(key);
                }
            };
            for mount in &config.mounts {
                record_local(MechanicalFeatureKind::Mount, &mount.id);
            }
            for closure in config.closure_mounts.iter().flatten() {
                record_local(MechanicalFeatureKind::ClosureMount, &closure.mount.id);
            }
            for support in &config.gasket_supports {
                record_local(MechanicalFeatureKind::GasketSupport, &support.id);
            }
            for rail in config.magnetic_rails.iter().flatten() {
                record_local(MechanicalFeatureKind::MagneticRail, &rail.id);
            }
        }
        Some(Self {
            instance_id: other_id,
            mapping,
            feature_links,
            local_only_features,
        })
    }

    pub fn project_point(&self, point: Vec2) -> Vec2 {
        pair::forward(self.mapping, point)
    }

    /// Geometric projection of `item` into the partner frame.
    pub fn project(&self, item: &PlacementItem) -> PlacementItem {
        match item {
            PlacementItem::Mount { mount, collection } => PlacementItem::Mount {
                mount: Mount {
                    at: self.project_point(mount.at),
                    ..mount.clone()
                },
                collection: *collection,
            },
            PlacementItem::GasketSupport { support } => PlacementItem::GasketSupport {
                support: MechanicalGasketSupport {
                    at: self.project_point(support.at),
                    tangent: pair::forward_vector(self.mapping, support.tangent),
                    normal: pair::forward_vector(self.mapping, support.normal),
                    ..support.clone()
                },
            },
            PlacementItem::MagneticRail { rail } => PlacementItem::MagneticRail {
                rail: ResolvedMagneticRail {
                    at: self.project_point(rail.at),
                    channel_center: self.project_point(rail.channel_center),
                    tangent: pair::forward_vector(self.mapping, rail.tangent),
                    normal: pair::forward_vector(self.mapping, rail.normal),
                    disc_centers: rail
                        .disc_centers
                        .iter()
                        .map(|&at| self.project_point(at))
                        .collect(),
                    ..rail.clone()
                },
            },
            PlacementItem::Battery { battery } => {
                let (x_axis, _) = battery_local_frame(battery.angle_deg);
                let x_axis = pair::forward_vector(self.mapping, x_axis);
                PlacementItem::Battery {
                    battery: MechanicalBattery {
                        at: self.project_point(battery.at),
                        cable_exit: self.project_point(battery.cable_exit),
                        angle_deg: normalize_battery_angle_deg(
                            x_axis.y.atan2(x_axis.x).to_degrees(),
                        ),
                        ..battery.clone()
                    },
                }
            }
        }
    }

    /// Partner projection respecting `PairFeature` link state (`Linked` vs `Local`/`Omitted`)
    /// and rewriting the partner item id when the correspondence uses a distinct feature id.
    pub fn project_for_partner(&self, item: &PlacementItem) -> Option<PlacementItem> {
        let key = match item {
            PlacementItem::Mount { mount, collection } => (
                match collection {
                    MountCollection::Suspension => MechanicalFeatureKind::Mount,
                    MountCollection::Closure => MechanicalFeatureKind::ClosureMount,
                },
                mount.id.clone(),
            ),
            PlacementItem::GasketSupport { support } => {
                if support.unlinked {
                    return None;
                }
                (MechanicalFeatureKind::GasketSupport, support.id.clone())
            }
            PlacementItem::MagneticRail { rail } => {
                if rail.unlinked {
                    return None;
                }
                (MechanicalFeatureKind::MagneticRail, rail.id.clone())
            }
            // The battery is a per-half cell, not a paired feature.
            PlacementItem::Battery { .. } => return None,
        };
        if self.local_only_features.contains(&key) {
            return None;
        }
        let partner_id = match self.feature_links.get(&key) {
            Some(link) if !link.linked => return None,
            Some(link) => Some(link.partner_feature_id.as_str()),
            None => None,
        };
        let mut projected = self.project(item);
        if let Some(id) = partner_id {
            match &mut projected {
                PlacementItem::Mount { mount, .. } => id.clone_into(&mut mount.id),
                PlacementItem::GasketSupport { support } => id.clone_into(&mut support.id),
                PlacementItem::MagneticRail { rail } => id.clone_into(&mut rail.id),
                PlacementItem::Battery { .. } => {}
            }
        }
        Some(projected)
    }
}

/// The typed half of one draft closure item. Candidates carry bare `Mount`s, so
/// the draft keeps each closure's kind and generated region beside them and
/// commits typed `ClosureMount`s.
#[derive(Clone, Debug, PartialEq)]
struct ClosureIdentity {
    kind: ClosureMountKind,
    region_id: Option<String>,
}

impl From<&ClosureMount> for ClosureIdentity {
    fn from(closure: &ClosureMount) -> Self {
        Self {
            kind: closure.kind,
            region_id: closure.region_id.clone(),
        }
    }
}

/// The uncommitted placement draft.
///
/// The draft owns its magnetic rails, every mount collection it contains, and
/// its gasket supports when any are present.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlacementDraft {
    pub candidates: Vec<PlacementCandidate>,
    removed_rails: Vec<MagneticRailAnchor>,
    track_closure_pins: bool,
    /// Kind and region of each closure item the draft was seeded or regenerated
    /// with, by mount id.
    closure_identities: BTreeMap<String, ClosureIdentity>,
    /// The kind a closure item with no recorded identity commits as; `None` when
    /// the architecture has no discrete closure mounts (magnetic rails).
    new_closure_kind: Option<ClosureMountKind>,
    /// True when the accepted document had no authored closure mounts, so
    /// materializing `SetClosureMounts` derives boss heights from `candidate_floor_z`.
    closures_were_unauthored: bool,
    /// Plate underside Z used to size unauthored `Rigid`/`Tray` closure bosses.
    closure_mount_top_z: Option<f64>,
}

impl PlacementDraft {
    /// Seeds a standalone draft from explicit candidates (preserving defaults
    /// for removed rails and closure pin tracking). A standalone draft has no
    /// architecture, so its closure items commit as rigid-enclosure screws.
    pub fn from_candidates(candidates: Vec<PlacementCandidate>) -> Self {
        Self {
            candidates,
            new_closure_kind: Some(ClosureMountKind::Screw),
            ..Self::default()
        }
    }

    pub fn from_accepted(config: &MechanicalConfiguration, assembly: &MechanicalAssembly) -> Self {
        Self::from_resolved(config, assembly)
    }

    /// Seeds the draft with accepted mounts and resolved closure and gasket geometry.
    pub fn from_resolved(config: &MechanicalConfiguration, assembly: &MechanicalAssembly) -> Self {
        let closure = match &config.architecture {
            EnclosureArchitecture::Gasket { closure, .. } => Some(closure),
            _ => None,
        };
        let suggested: Vec<Mount> = assembly
            .suggested_mounts
            .iter()
            .map(|closure| closure.mount.clone())
            .collect();
        let authored_closures: Option<Vec<Mount>> = config
            .effective_closure_mounts()
            .map(|closures| closures.into_iter().map(|closure| closure.mount).collect())
            .filter(|mounts: &Vec<Mount>| !mounts.is_empty() || suggested.is_empty());
        let magnets = matches!(closure, Some(CaseClosureSpec::Magnets { .. }));
        let closures: Vec<Mount> = match closure {
            Some(CaseClosureSpec::MagneticRails { .. }) => Vec::new(),
            _ if magnets && !suggested.is_empty() => suggested,
            _ => authored_closures.clone().unwrap_or(suggested),
        };
        let mut candidates: Vec<PlacementCandidate> = config
            .mounts
            .iter()
            .map(|mount| (mount, MountCollection::Suspension))
            .chain(
                closures
                    .iter()
                    .map(|mount| (mount, MountCollection::Closure)),
            )
            .map(|(mount, collection)| PlacementCandidate {
                item: PlacementItem::Mount {
                    mount: mount.clone(),
                    collection,
                },
                pinned: magnets
                    && collection == MountCollection::Closure
                    && match config.pinned_closure_mount_ids.as_ref() {
                        Some(pinned_ids) => pinned_ids.iter().any(|id| id == &mount.id),
                        None => authored_closures.as_ref().is_some_and(|authored| {
                            authored.iter().any(|site| site.id == mount.id)
                        }),
                    },
            })
            .collect();
        candidates.extend(
            assembly
                .gasket_supports
                .iter()
                .map(|support| PlacementCandidate {
                    pinned: support.placement == Some(GasketPlacement::User),
                    item: PlacementItem::GasketSupport {
                        support: support.clone(),
                    },
                }),
        );
        candidates.extend(assembly.magnetic_rails.iter().map(|rail| {
            PlacementCandidate {
                pinned: config
                    .magnetic_rails
                    .iter()
                    .flatten()
                    .find(|anchor| anchor.id == rail.id)
                    .map_or(rail.placement == Some(GasketPlacement::User), |anchor| {
                        anchor.placement != Some(GasketPlacement::Generated)
                    }),
                item: PlacementItem::MagneticRail { rail: rail.clone() },
            }
        }));
        candidates.extend(config.battery.iter().map(|battery| PlacementCandidate {
            item: PlacementItem::Battery {
                battery: battery.clone(),
            },
            pinned: true,
        }));
        Self {
            candidates,
            removed_rails: config
                .magnetic_rails
                .iter()
                .flatten()
                .filter(|anchor| anchor.suppressed)
                .cloned()
                .collect(),
            track_closure_pins: magnets,
            // Saved entries come last so they win over suggestions with the same id.
            closure_identities: assembly
                .suggested_mounts
                .iter()
                .chain(config.effective_closure_mounts().unwrap_or_default().iter())
                .map(|closure| (closure.mount.id.clone(), closure.into()))
                .collect(),
            new_closure_kind: config.architecture.expected_closure_mount_kind(),
            closures_were_unauthored: !config.has_authored_closure_mounts(),
            closure_mount_top_z: matches!(
                config.architecture,
                EnclosureArchitecture::Rigid { .. } | EnclosureArchitecture::Tray { .. }
            )
            .then_some(config.plate_to_pcb),
        }
    }

    /// Records the typed closure mounts behind regenerated closure suggestions,
    /// and the closure kind `architecture` gives closure items with none. A
    /// pinned closure keeps the identity it was placed with.
    pub fn adopt_generated_closures(
        &mut self,
        architecture: &EnclosureArchitecture,
        closures: impl IntoIterator<Item = ClosureMount>,
    ) {
        self.new_closure_kind = architecture.expected_closure_mount_kind();
        for closure in closures {
            if !self
                .get(&closure.mount.id)
                .is_some_and(|candidate| candidate.pinned)
            {
                self.closure_identities
                    .insert(closure.mount.id.clone(), (&closure).into());
            }
        }
    }

    /// Refreshes closure policy metadata from a freshly captured baseline
    /// `base` while preserving recorded identities for already-pinned closures.
    pub fn sync_closure_metadata_from(&mut self, base: &PlacementDraft) {
        self.track_closure_pins = base.track_closure_pins;
        self.new_closure_kind = base.new_closure_kind;
        self.closures_were_unauthored = base.closures_were_unauthored;
        self.closure_mount_top_z = base.closure_mount_top_z;
        for (id, identity) in &base.closure_identities {
            if !self.get(id).is_some_and(|candidate| candidate.pinned) {
                self.closure_identities.insert(id.clone(), identity.clone());
            } else {
                self.closure_identities
                    .entry(id.clone())
                    .or_insert_with(|| identity.clone());
            }
        }
    }

    /// `mount` as the typed closure it commits as: its recorded kind and region,
    /// or a fresh closure of the architecture's kind.
    fn typed_closure(&self, mount: Mount) -> Result<ClosureMount, String> {
        if let Some(identity) = self.closure_identities.get(&mount.id) {
            return Ok(ClosureMount {
                kind: identity.kind,
                region_id: identity.region_id.clone(),
                mount,
            });
        }
        match self.new_closure_kind {
            Some(kind) => Ok(ClosureMount::new(kind, mount)),
            None => Err(format!(
                "Closure mount {} cannot be placed: a magnetic-rail closure has no discrete closure mounts.",
                mount.id
            )),
        }
    }

    pub fn removed_rails(&self) -> &[MagneticRailAnchor] {
        &self.removed_rails
    }

    pub fn get(&self, id: &str) -> Option<&PlacementCandidate> {
        self.candidates
            .iter()
            .find(|candidate| candidate.item.id() == id)
    }

    /// Moves (or inserts) `item` and pins it at its new location.
    pub fn place(&mut self, item: PlacementItem) {
        if matches!(item, PlacementItem::MagneticRail { .. }) {
            let id = item.id().to_owned();
            self.removed_rails.retain(|rail| rail.id != id);
        }
        let candidate = PlacementCandidate { item, pinned: true };
        match self
            .candidates
            .iter_mut()
            .find(|existing| existing.item.id() == candidate.item.id())
        {
            Some(existing) => *existing = candidate,
            None => self.candidates.push(candidate),
        }
    }

    /// Removes `id` from the draft. Removed magnetic rails are recorded with
    /// `suppressed: true` so committing suppresses auto-fill on that run. The
    /// battery is never removed: disabling it is a battery setting, not a
    /// placement edit.
    pub fn remove(&mut self, id: &str) -> bool {
        let Some(index) = self.candidates.iter().position(|candidate| {
            candidate.item.id() == id && !matches!(candidate.item, PlacementItem::Battery { .. })
        }) else {
            return false;
        };
        let removed = self.candidates.remove(index);
        if let PlacementItem::MagneticRail { rail } = removed.item {
            let anchor = MagneticRailAnchor {
                id: rail.id,
                region_id: rail.region_id,
                outline_key: rail.outline_key,
                anchor: rail.anchor,
                length: Some(rail.length),
                placement: Some(GasketPlacement::User),
                unlinked: rail.unlinked,
                suppressed: true,
            };
            match self
                .removed_rails
                .iter_mut()
                .find(|existing| existing.id == anchor.id)
            {
                Some(existing) => *existing = anchor,
                None => self.removed_rails.push(anchor),
            }
        }
        true
    }

    /// The draft's battery cell, when the configuration has one.
    pub fn battery(&self) -> Option<&MechanicalBattery> {
        self.candidates
            .iter()
            .find_map(|candidate| match &candidate.item {
                PlacementItem::Battery { battery } => Some(battery),
                _ => None,
            })
    }

    /// Moves the battery cell to `at` and turns it to `angle_deg`, carrying
    /// the cable exit rigidly with the cell. Returns `false` (and leaves the
    /// draft unchanged) when the draft has no battery or the pose is not finite.
    pub fn set_battery_pose(&mut self, at: Vec2, angle_deg: f64) -> bool {
        if !at.is_finite() || !angle_deg.is_finite() {
            return false;
        }
        let Some(mut battery) = self.battery().cloned() else {
            return false;
        };
        let angle_deg = normalize_battery_angle_deg(angle_deg);
        battery.cable_exit = rotated_battery_exit(&battery, angle_deg);
        battery.angle_deg = angle_deg;
        battery.cable_exit = Vec2 {
            x: battery.cable_exit.x + (at.x - battery.at.x),
            y: battery.cable_exit.y + (at.y - battery.at.y),
        };
        battery.at = at;
        self.place(PlacementItem::Battery { battery });
        true
    }

    pub fn set_pinned(&mut self, id: &str, pinned: bool) -> bool {
        match self
            .candidates
            .iter_mut()
            .find(|candidate| candidate.item.id() == id)
        {
            Some(candidate) => {
                candidate.pinned = pinned;
                true
            }
            None => false,
        }
    }

    pub(super) fn mount_collections(&self) -> Vec<MountCollection> {
        let mut collections = Vec::new();
        for candidate in &self.candidates {
            if let PlacementItem::Mount { collection, .. } = &candidate.item
                && !collections.contains(collection)
            {
                collections.push(*collection);
            }
        }
        collections
    }

    pub(super) fn mounts(&self, collection: MountCollection) -> Vec<Mount> {
        self.candidates
            .iter()
            .filter_map(|candidate| match &candidate.item {
                PlacementItem::Mount {
                    mount,
                    collection: owner,
                } if *owner == collection => Some(mount.clone()),
                _ => None,
            })
            .collect()
    }

    fn committed_mounts(&self, collection: MountCollection) -> Vec<Mount> {
        if collection == MountCollection::Closure && self.track_closure_pins {
            self.candidates
                .iter()
                .filter_map(|candidate| match &candidate.item {
                    PlacementItem::Mount {
                        mount,
                        collection: MountCollection::Closure,
                    } if candidate.pinned => Some(mount.clone()),
                    _ => None,
                })
                .collect()
        } else {
            self.mounts(collection)
        }
    }

    fn supports(&self) -> impl Iterator<Item = &MechanicalGasketSupport> {
        self.candidates
            .iter()
            .filter_map(|candidate| match &candidate.item {
                PlacementItem::GasketSupport { support } => Some(support),
                _ => None,
            })
    }

    fn rails(&self) -> impl Iterator<Item = (&ResolvedMagneticRail, bool)> {
        self.candidates
            .iter()
            .filter_map(|candidate| match &candidate.item {
                PlacementItem::MagneticRail { rail } => Some((rail, candidate.pinned)),
                _ => None,
            })
    }

    fn mounts_equal_unordered(a: &[Mount], b: &[Mount]) -> bool {
        a.len() == b.len()
            && a.iter().all(|mount| b.contains(mount))
            && b.iter().all(|mount| a.contains(mount))
    }

    fn mounts_collection_changed(
        &self,
        base: &PlacementDraft,
        collection: MountCollection,
    ) -> bool {
        !Self::mounts_equal_unordered(
            &self.committed_mounts(collection),
            &base.committed_mounts(collection),
        )
    }

    /// True when applying this draft against `base` will emit `SetClosureMounts`
    /// for previously unauthored closure mounts (including order-insensitive
    /// edits such as additions, moves, or removal-only changes).
    pub fn will_materialize_unauthored_closures(&self, base: &PlacementDraft) -> bool {
        self.closures_were_unauthored
            && self.mounts_collection_changed(base, MountCollection::Closure)
    }

    /// Unchanged candidate IDs in `self` that lowering against `base` will
    /// persist on Apply (newly materialized unauthored closures, newly pinned
    /// discrete magnets, or newly pinned magnetic rails).
    pub fn materialized_item_ids(&self, base: &PlacementDraft) -> Vec<String> {
        let closures_changed = self.mounts_collection_changed(base, MountCollection::Closure);
        let (committed_closures, base_committed_closures) = if closures_changed {
            (
                self.committed_mounts(MountCollection::Closure),
                base.committed_mounts(MountCollection::Closure),
            )
        } else {
            (Vec::new(), Vec::new())
        };
        let current_pinned_rails = self.pinned_rails();
        let base_pinned_rails = base.pinned_rails();
        let mut ids = Vec::new();
        for candidate in &self.candidates {
            let id = candidate.item.id();
            if !base.get(id).is_some_and(|prev| prev.item == candidate.item) {
                continue;
            }
            let persisted = match &candidate.item {
                PlacementItem::Mount {
                    mount,
                    collection: MountCollection::Closure,
                } if closures_changed => {
                    committed_closures.contains(mount)
                        && (self.closures_were_unauthored
                            || !base_committed_closures.contains(mount))
                }
                PlacementItem::MagneticRail { rail } => current_pinned_rails
                    .get(rail.id.as_str())
                    .is_some_and(|anchor| base_pinned_rails.get(rail.id.as_str()) != Some(anchor)),
                _ => false,
            };
            if persisted {
                ids.push(id.to_owned());
            }
        }
        ids
    }

    /// Every candidate item from `self` or `base` that lowering against `base`
    /// will submit as a pair-syncable edit (`SetSuspensionMounts`,
    /// `SetClosureMounts`, `SetGasketSupportPlacement`/`Reset`, or
    /// `MagneticRail` pin/remove/upsert).
    pub fn pair_affected_items<'a>(&'a self, base: &'a PlacementDraft) -> Vec<&'a PlacementItem> {
        let mut items = Vec::new();
        for collection in [MountCollection::Suspension, MountCollection::Closure] {
            if !self.mounts_collection_changed(base, collection) {
                continue;
            }
            let committed = self.committed_mounts(collection);
            let base_committed = base.committed_mounts(collection);
            let materialize_all =
                collection == MountCollection::Closure && self.closures_were_unauthored;
            for candidate in &self.candidates {
                let PlacementItem::Mount {
                    mount,
                    collection: owner,
                } = &candidate.item
                else {
                    continue;
                };
                if *owner != collection || !committed.contains(mount) {
                    continue;
                }
                if materialize_all || !base_committed.contains(mount) {
                    items.push(&candidate.item);
                }
            }
            for candidate in &base.candidates {
                let PlacementItem::Mount {
                    mount,
                    collection: owner,
                } = &candidate.item
                else {
                    continue;
                };
                if *owner == collection
                    && base_committed.contains(mount)
                    && !committed.iter().any(|current| current.id == mount.id)
                {
                    items.push(&candidate.item);
                }
            }
        }
        let dropped_any_support = base
            .supports()
            .any(|known| !self.supports().any(|current| current.id == known.id));
        if dropped_any_support {
            for candidate in self.candidates.iter().chain(base.candidates.iter()) {
                if matches!(candidate.item, PlacementItem::GasketSupport { .. }) {
                    items.push(&candidate.item);
                }
            }
        } else {
            for candidate in &self.candidates {
                if let PlacementItem::GasketSupport { support } = &candidate.item
                    && !base.supports().any(|known| known == support)
                {
                    items.push(&candidate.item);
                }
            }
        }
        let current_pinned = self.pinned_rails();
        let base_pinned = base.pinned_rails();
        for candidate in &self.candidates {
            if let PlacementItem::MagneticRail { rail } = &candidate.item {
                let unpinned_now = !candidate.pinned && base_pinned.contains_key(rail.id.as_str());
                let anchor_changed =
                    current_pinned.get(rail.id.as_str()) != base_pinned.get(rail.id.as_str());
                let item_changed = base.get(&rail.id).is_none_or(|b| b.item != candidate.item);
                if unpinned_now || anchor_changed || item_changed {
                    items.push(&candidate.item);
                }
            }
        }
        for candidate in &base.candidates {
            if let PlacementItem::MagneticRail { rail } = &candidate.item
                && self.get(&rail.id).is_none()
            {
                items.push(&candidate.item);
            }
        }
        items
    }

    /// True when any pair-syncable change against `base` (including a newly
    /// removed magnetic rail anchor recorded in `removed_rails`) projects onto
    /// the partner half via `mirror`.
    pub fn pair_affects_partner(&self, base: &PlacementDraft, mirror: &MirrorPartner) -> bool {
        if self
            .pair_affected_items(base)
            .into_iter()
            .any(|item| mirror.project_for_partner(item).is_some())
        {
            return true;
        }
        let current_pinned = self.pinned_rails();
        self.removed_rails.iter().any(|anchor| {
            !current_pinned.contains_key(anchor.id.as_str())
                && !base.removed_rails.contains(anchor)
                && !anchor.unlinked
                && !mirror
                    .local_only_features
                    .contains(&(MechanicalFeatureKind::MagneticRail, anchor.id.clone()))
                && mirror
                    .feature_links
                    .get(&(MechanicalFeatureKind::MagneticRail, anchor.id.clone()))
                    .is_none_or(|link| link.linked)
        })
    }

    fn pinned_closure_ids(&self) -> Vec<String> {
        self.candidates
            .iter()
            .filter_map(|candidate| match &candidate.item {
                PlacementItem::Mount {
                    mount,
                    collection: MountCollection::Closure,
                } if candidate.pinned => Some(mount.id.clone()),
                _ => None,
            })
            .collect()
    }

    fn pinned_rails(&self) -> BTreeMap<&str, MagneticRailAnchor> {
        self.rails()
            .filter(|(_, pinned)| *pinned)
            .map(|(rail, _)| {
                (
                    rail.id.as_str(),
                    MagneticRailAnchor {
                        id: rail.id.clone(),
                        region_id: rail.region_id.clone(),
                        outline_key: rail.outline_key.clone(),
                        anchor: rail.anchor,
                        length: Some(rail.length),
                        placement: Some(GasketPlacement::User),
                        unlinked: rail.unlinked,
                        suppressed: false,
                    },
                )
            })
            .collect()
    }

    /// Replaces every unpinned item with `suggestions`, preserving pinned
    /// items exactly (position, order, id). A suggestion is dropped when it
    /// reuses a pinned id, crowds a pinned peer, or intersects pinned hardware
    /// when either item is a magnetic closure.
    pub fn regenerate_unpinned(
        &self,
        evaluator: &PlacementEvaluator,
        suggestions: impl IntoIterator<Item = PlacementItem>,
    ) -> Self {
        let pinned: Vec<PlacementCandidate> = self
            .candidates
            .iter()
            .filter(|candidate| candidate.pinned)
            .cloned()
            .collect();
        let snapshot = &evaluator.snapshot;
        // The battery already participates as a snapshot keepout; keep it out
        // of the peer-spacing set so seeding it leaves suggestions unchanged.
        let pinned_geometry: Vec<_> = pinned
            .iter()
            .filter(|candidate| !matches!(candidate.item, PlacementItem::Battery { .. }))
            .map(|candidate| {
                let target = candidate.item.drag_target();
                (
                    magnetic_target(snapshot, &target).is_some(),
                    lower_peer(snapshot, &target),
                    evaluator.geometry(&candidate.item),
                )
            })
            .collect();
        let mut candidates = pinned;
        for suggestion in suggestions {
            if candidates
                .iter()
                .any(|candidate| candidate.item.id() == suggestion.id())
            {
                continue;
            }
            if let PlacementItem::MagneticRail { rail } = &suggestion
                && self.rail_is_suppressed(snapshot, rail)
            {
                continue;
            }
            let target = suggestion.drag_target();
            let is_magnetic = magnetic_target(snapshot, &target).is_some();
            let geometry = evaluator.geometry(&suggestion);
            let lowered = lower_peer(snapshot, &target);
            let conflicts =
                pinned_geometry
                    .iter()
                    .any(|(pinned_magnetic, peer, pinned_geometry)| {
                        if is_magnetic || *pinned_magnetic {
                            let required = magnetic_min_wall(snapshot)
                                .max(snapshot.clearance)
                                .max(PEER_GAP_MM);
                            return lowered.as_ref().zip(peer.as_ref()).is_some_and(|(a, b)| {
                                peer_gaps(a, b, required).any(|(gap, _)| gap + 1e-6 < required)
                            });
                        }
                        geometry
                            .as_ref()
                            .zip(pinned_geometry.as_ref())
                            .is_some_and(|(a, b)| {
                                if std::mem::discriminant(a) != std::mem::discriminant(b) {
                                    return false;
                                }
                                let (a_points, a_circle) = a.footprint();
                                let (b_points, b_circle) = b.footprint();
                                signed_gap(a_points, a_circle, b_points, b_circle).0 < PEER_GAP_MM
                            })
                    });
            if !conflicts {
                candidates.push(PlacementCandidate {
                    item: suggestion,
                    pinned: false,
                });
            }
        }
        Self {
            candidates,
            removed_rails: self.removed_rails.clone(),
            track_closure_pins: self.track_closure_pins,
            closure_identities: self.closure_identities.clone(),
            new_closure_kind: self.new_closure_kind,
            closures_were_unauthored: self.closures_were_unauthored,
            closure_mount_top_z: self.closure_mount_top_z,
        }
    }

    /// Lowers the difference from `base` (the draft the tool opened with) to an
    /// ordered edit batch: one `SetSuspensionMounts` / `SetClosureMounts` per
    /// changed collection (each closure carrying its recorded kind and region),
    /// then one `SetGasketSupportPlacement` per moved support (with its linked
    /// partner's anchor when the partner is in the draft), followed by any
    /// change to the authored rail anchors, then one battery `SetPlacement`
    /// when the cell moved or turned. Commit the result
    /// as one batch so Apply is a single revision and a single Undo step.
    ///
    /// Errors when a closure item has no recorded identity and the architecture
    /// has no closure kind to give it (magnetic rails).
    pub fn commit_edits(
        &self,
        base: &PlacementDraft,
        target: &MechanicalTarget,
        mounting_hole: Option<&PartDefinition>,
    ) -> Result<Vec<MechanicalEdit>, String> {
        self.commit_edits_with_floor(base, target, mounting_hole, None)
    }

    /// Lower the difference from `base` into an atomic edit batch while sizing
    /// newly materialized unauthored closure boss heights to `candidate_floor_z`.
    pub fn commit_edits_with_floor(
        &self,
        base: &PlacementDraft,
        target: &MechanicalTarget,
        mounting_hole: Option<&PartDefinition>,
        candidate_floor_z: Option<f64>,
    ) -> Result<Vec<MechanicalEdit>, String> {
        let edit = |change| MechanicalEdit {
            target: target.clone(),
            change,
            mounting_hole: mounting_hole.map(|definition| Box::new(definition.clone())),
        };
        let mut edits = Vec::new();
        let mut collections = base.mount_collections();
        for collection in self.mount_collections() {
            if !collections.contains(&collection) {
                collections.push(collection);
            }
        }
        for collection in collections {
            if !self.mounts_collection_changed(base, collection) {
                continue;
            }
            let mut mounts = self.committed_mounts(collection);
            if collection == MountCollection::Closure
                && self.closures_were_unauthored
                && let (Some(floor_z), Some(plate_bottom)) =
                    (candidate_floor_z, self.closure_mount_top_z)
            {
                for mount in &mut mounts {
                    adjust_unauthored_closure_mount_for_floor(mount, plate_bottom, floor_z);
                }
            }
            let change = match collection {
                MountCollection::Suspension => MountChange::SetSuspensionMounts(mounts),
                MountCollection::Closure => MountChange::SetClosureMounts(
                    mounts
                        .into_iter()
                        .map(|mount| self.typed_closure(mount))
                        .collect::<Result<_, _>>()?,
                ),
            };
            edits.push(edit(MechanicalChange::Mount(change)));
        }
        if self.track_closure_pins || base.track_closure_pins {
            let pinned_ids = self.pinned_closure_ids();
            if pinned_ids != base.pinned_closure_ids() {
                edits.push(edit(MechanicalChange::Mount(MountChange::SetClosurePins(
                    pinned_ids,
                ))));
            }
        }
        let anchor = |support: &MechanicalGasketSupport| MechanicalGasketAnchor {
            length: Some(support.length),
            width: Some(support.width),
            placement: Some(GasketPlacement::User),
            id: support.id.clone(),
            region_id: support.region_id.clone(),
            outline_key: support.outline_key.clone(),
            anchor: support.anchor,
            unlinked: support.unlinked,
        };
        let dropped_any_support = base
            .supports()
            .any(|known| !self.supports().any(|current| current.id == known.id));
        if dropped_any_support {
            edits.push(edit(MechanicalChange::GasketSupport(
                GasketSupportChange::Reset,
            )));
        }
        let mut emitted: Vec<&str> = Vec::new();
        for support in self.supports() {
            if emitted.contains(&support.id.as_str())
                || (!dropped_any_support && base.supports().any(|known| known == support))
            {
                continue;
            }
            // Physical pairs own their linked anchors outside the local
            // configuration. Materialize the visible member before editing it.
            if let MechanicalTarget::Instance { instance_id } = target
                && support.unlinked
                && base.supports().any(|old| {
                    old.id == support.id
                        && !old.unlinked
                        && old.pair_id.is_some()
                        && old.mirror_axis.is_none()
                })
            {
                edits.push(edit(MechanicalChange::Pair(PairChange::MakeFeatureLocal {
                    feature_id: support.id.clone(),
                    instance_id: instance_id.clone(),
                })));
            }
            let mut anchors = vec![anchor(support)];
            emitted.push(&support.id);
            if !support.unlinked
                && let Some(partner) = support.pair_id.as_deref().and_then(|id| {
                    self.supports()
                        .find(|other| other.id == id && other.id != support.id)
                })
            {
                anchors.push(anchor(partner));
                emitted.push(&partner.id);
            }
            edits.push(edit(MechanicalChange::GasketSupport(
                GasketSupportChange::SetPlacement {
                    support_id: support.id.clone(),
                    anchors,
                },
            )));
        }
        let current_pinned = self.pinned_rails();
        let base_pinned = base.pinned_rails();
        for id in base_pinned.keys() {
            if self.rails().any(|(rail, pinned)| rail.id == *id && !pinned) {
                edits.push(edit(MechanicalChange::MagneticRail(
                    MagneticRailChange::Remove {
                        rail_id: (*id).to_owned(),
                    },
                )));
            }
        }
        let mut upserts: Vec<MagneticRailAnchor> = current_pinned
            .iter()
            .filter(|(id, anchor)| base_pinned.get(*id) != Some(*anchor))
            .map(|(_, anchor)| anchor.clone())
            .collect();
        for anchor in &self.removed_rails {
            if !current_pinned.contains_key(anchor.id.as_str())
                && !base.removed_rails.contains(anchor)
            {
                upserts.push(anchor.clone());
            }
        }
        if !upserts.is_empty() {
            edits.push(edit(MechanicalChange::MagneticRail(
                MagneticRailChange::SetPlacement { rails: upserts },
            )));
        }
        if let (Some(battery), Some(known)) = (self.battery(), base.battery())
            && (battery.at, battery.cable_exit, battery.angle_deg)
                != (known.at, known.cable_exit, known.angle_deg)
        {
            edits.push(edit(MechanicalChange::Battery(
                BatteryChange::SetPlacement {
                    at: battery.at,
                    cable_exit: battery.cable_exit,
                    angle_deg: Some(battery.angle_deg),
                },
            )));
        }
        Ok(edits)
    }

    fn rail_is_suppressed(
        &self,
        snapshot: &LiveClearanceSnapshot,
        rail: &ResolvedMagneticRail,
    ) -> bool {
        if self.removed_rails.iter().any(|sup| sup.id == rail.id) {
            return true;
        }
        let runs = straight_rail_runs(&rail.region_id, &snapshot.tracks);
        let run = current_straight_rail_run(rail, &runs);
        let wall = magnetic_min_wall(snapshot).max(0.0);
        self.removed_rails
            .iter()
            .filter(|sup| sup.suppressed && sup.region_id == rail.region_id)
            .any(|sup| {
                if let Some((run, s_rail)) = run {
                    let a = if sup.anchor < run.start_anchor - 1e-9 {
                        sup.anchor + 1.0
                    } else {
                        sup.anchor
                    };
                    if a < run.start_anchor - 1e-6 || a > run.end_anchor + 1e-6 {
                        return false;
                    }
                    let frac = (a - run.start_anchor) / (run.end_anchor - run.start_anchor);
                    let s_sup = frac * run.span;
                    let sup_half = sup.length.unwrap_or(rail.length) / 2.0 + wall;
                    let rail_half = rail.length / 2.0;
                    (s_rail - rail_half) < s_sup + sup_half - 1e-6
                        && (s_rail + rail_half) > s_sup - sup_half + 1e-6
                } else {
                    let delta = (rail.anchor - sup.anchor).rem_euclid(1.0);
                    delta.min(1.0 - delta) < 1e-3
                }
            })
    }
}

/// Commits an Apply batch atomically at `expected_revision`: every edit lands
/// or none does. The engine's `EditOperation::ApplyMechanicalEdits` wraps the
/// same call, so the session records it as one revision and one Undo step.
pub fn commit_placement_draft(
    document: &mut ProjectDoc,
    board_contours: &[BoardContours],
    expected_revision: u64,
    edits: &[MechanicalEdit],
    identities: &MechanicalIdentityLedger,
) -> Result<Vec<String>, String> {
    if document.revision != expected_revision {
        return Err(format!(
            "Document revision {} does not match expected revision {expected_revision}.",
            document.revision
        ));
    }
    apply_batch_with_ledger(document, board_contours, edits, identities)
}

/// Human labels for keepout owners in one board scope.
#[derive(Clone, Debug, Default)]
struct ObstacleLabels {
    /// Part or opening id -> (controller?, component label, port label).
    owners: BTreeMap<String, OwnerLabel>,
}

#[derive(Clone, Debug, Default)]
struct OwnerLabel {
    controller: bool,
    name: Option<String>,
    port: Option<String>,
}

/// Shared `LiveBlockerKind` -> `PlacementObstacleKind` mapping used by both
/// draft attribution and live viewport guidance.
pub fn live_blocker_obstacle_kind(
    kind: LiveBlockerKind,
    blocker_id: &str,
    is_controller: bool,
) -> PlacementObstacleKind {
    match kind {
        LiveBlockerKind::Switch => PlacementObstacleKind::Switch,
        LiveBlockerKind::HotswapSocket => PlacementObstacleKind::HotswapSocket,
        LiveBlockerKind::Component if is_controller => PlacementObstacleKind::Controller,
        LiveBlockerKind::Component => PlacementObstacleKind::Component,
        LiveBlockerKind::Stabilizer => PlacementObstacleKind::Stabilizer,
        LiveBlockerKind::Battery => PlacementObstacleKind::Battery,
        LiveBlockerKind::Port => PlacementObstacleKind::PortOpening,
        LiveBlockerKind::CaseWall if blocker_id == BLOCKER_CASE_HOLE => {
            PlacementObstacleKind::CutoutHole
        }
        LiveBlockerKind::CaseWall => PlacementObstacleKind::CaseWall,
        LiveBlockerKind::CaseExterior => PlacementObstacleKind::CaseExterior,
        LiveBlockerKind::Pcb => PlacementObstacleKind::Pcb,
        LiveBlockerKind::StepLip => PlacementObstacleKind::StepLip,
        LiveBlockerKind::MagneticFit => PlacementObstacleKind::MagneticFit,
        LiveBlockerKind::SiblingMount => PlacementObstacleKind::SiblingMount,
        LiveBlockerKind::SiblingMagneticRail => PlacementObstacleKind::SiblingMagneticRail,
        LiveBlockerKind::SiblingGasket => PlacementObstacleKind::SiblingGasket,
        LiveBlockerKind::KeycapEnvelope => PlacementObstacleKind::KeycapEnvelope,
    }
}

impl ObstacleLabels {
    fn from_document(document: &ProjectDoc, config: &MechanicalConfiguration) -> Self {
        let mut owners: BTreeMap<String, OwnerLabel> = BTreeMap::new();
        if let Some(board) = document.boards.iter().find(|b| b.id == config.board_id) {
            for part in document
                .parts
                .iter()
                .filter(|part| board.part_ids.contains(&part.id))
            {
                let Some(definition) = document
                    .definitions
                    .iter()
                    .find(|definition| definition.id == part.definition_id)
                else {
                    continue;
                };
                let entry = owners.entry(part.id.clone()).or_default();
                entry.controller = crate::mechanical::ports::is_controller(definition);
                entry.name = Some(definition.name.clone());
            }
            for (part, label) in crate::mechanical::auto_port_candidates(document, &board.id) {
                owners.entry(part.id.clone()).or_default().port = Some(format!("{label} opening"));
            }
        }
        for opening in config.openings.iter().flatten() {
            owners.entry(opening.id.clone()).or_default().port = Some("case opening".into());
        }
        Self { owners }
    }

    fn owner(&self, id: &str) -> Option<&OwnerLabel> {
        self.owners.get(id).or_else(|| {
            // Under-controller solver findings tag the corridor failure mode
            // (`{part}:corridor`, `{part}:seating`, `{part}:pins`,
            // `{part}:housing`, `{part}:above-pcb`); attribute to the controller.
            id.rsplit_once(':')
                .and_then(|(part, _)| self.owners.get(part))
        })
    }
}

/// A keepout's XY ring, bounds, and Z band.
type KeepoutFootprint = (Vec<Vec2>, (Vec2, Vec2), (f64, f64));

/// Saved snapshot battery fields restored on exit from `evaluate_item`.
struct SavedBatterySwap {
    battery: Option<MechanicalBattery>,
    keepout: Option<KeepoutFootprint>,
    stack_range: (f64, f64),
    active_floor_z: Option<f64>,
    shell_floor: Option<f64>,
    shell_roof: Option<f64>,
    tower_floor: Option<f64>,
}

#[derive(Clone, Debug, Default)]
enum MirrorSnapshotState {
    #[default]
    Unset,
    Loaded(Box<LiveClearanceSnapshot>),
    Unavailable(String),
}

/// Formats the blocking label shown when a mirrored split partner fails
/// live clearance resolution.
pub fn partner_unavailable_label(reason: &str) -> String {
    let trimmed = reason.trim();
    if trimmed.is_empty() {
        "Partner half · clearance validation unavailable".into()
    } else {
        format!("Partner half · clearance validation unavailable ({trimmed})")
    }
}

struct SavedDraftPeerSwap {
    mounts: Vec<(Mount, MountCollection)>,
    supports: Option<Vec<MechanicalGasketSupport>>,
    magnetic_rails: Vec<ResolvedMagneticRail>,
    retired_mounts: Vec<String>,
}

struct SnapshotQueryIgnoringRetired<'a> {
    snapshot: &'a LiveClearanceSnapshot,
    retired: &'a [String],
}

impl BatteryObstacleQuery for SnapshotQueryIgnoringRetired<'_> {
    fn pcb_bottom(&self) -> f64 {
        self.snapshot.pcb_bottom()
    }

    fn visit_overlaps(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        visit: &mut ObstacleVisitor<'_>,
    ) {
        self.snapshot.visit_overlaps_with_purpose(
            points,
            bounds,
            &mut |owner, kind, _, z_range| {
                if !self.retired.iter().any(|id| id == owner) {
                    visit(owner, kind, z_range);
                }
            },
        );
    }

    fn visit_overlaps_with_purpose(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        visit: &mut ObstaclePurposeVisitor<'_>,
    ) {
        self.snapshot.visit_overlaps_with_purpose(
            points,
            bounds,
            &mut |owner, kind, purpose, z_range| {
                if !self.retired.iter().any(|id| id == owner) {
                    visit(owner, kind, purpose, z_range);
                }
            },
        );
    }

    fn min_obstacle_clearance_mm(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        z_range: (f64, f64),
    ) -> f64 {
        let mut best = f64::INFINITY;
        for entry in &self.snapshot.keepouts {
            if self.retired.iter().any(|id| id == &entry.owner) {
                continue;
            }
            if let Some(d) = obstacle_horizontal_clearance_mm(
                entry.kind,
                entry.purpose,
                &entry.points,
                entry.bounds,
                entry.circle,
                entry.z_range,
                points,
                bounds,
                self.snapshot.pcb_bottom,
                z_range,
                best,
            ) {
                best = best.min(d);
                if best <= 0.0 {
                    return 0.0;
                }
            }
        }
        best
    }
}

fn split_mounts_by_collection(mounts: &[(Mount, MountCollection)]) -> (Vec<Mount>, Vec<Mount>) {
    let mut suspension = Vec::new();
    let mut closure = Vec::new();
    for (mount, collection) in mounts {
        match collection {
            MountCollection::Suspension => suspension.push(mount.clone()),
            MountCollection::Closure => closure.push(mount.clone()),
        }
    }
    (suspension, closure)
}

/// Real-time evaluator for one accepted `(scope, revision)`.
#[derive(Clone, Debug)]
pub struct PlacementEvaluator {
    snapshot: LiveClearanceSnapshot,
    mirror_snapshot: MirrorSnapshotState,
    labels: ObstacleLabels,
    board_id: String,
    mirror: Option<MirrorPartner>,
}

impl PlacementEvaluator {
    /// Builds the evaluator from the same inputs as [`super::build_live_snapshot`].
    pub fn new(
        document: &ProjectDoc,
        inputs: &MechanicalInputs,
        assembly: &MechanicalAssembly,
    ) -> Self {
        let snapshot = super::build_live_snapshot(document, inputs, assembly);
        Self::from_snapshot(snapshot, document, &inputs.configuration)
    }

    pub fn from_snapshot(
        snapshot: LiveClearanceSnapshot,
        document: &ProjectDoc,
        config: &MechanicalConfiguration,
    ) -> Self {
        Self {
            snapshot,
            mirror_snapshot: MirrorSnapshotState::Unset,
            labels: ObstacleLabels::from_document(document, config),
            board_id: config.board_id.clone(),
            mirror: None,
        }
    }

    /// Adds mirrored-partner preview geometry to every evaluation.
    pub fn with_mirror(mut self, mirror: Option<MirrorPartner>) -> Self {
        self.mirror = mirror;
        self
    }

    /// Uses the companion half's clearance snapshot for mirrored preview geometry.
    pub fn with_mirror_snapshot(mut self, snapshot: Option<LiveClearanceSnapshot>) -> Self {
        self.mirror_snapshot = match snapshot {
            Some(snapshot) => MirrorSnapshotState::Loaded(Box::new(snapshot)),
            None => MirrorSnapshotState::Unset,
        };
        self
    }

    /// Retains either the companion half's resolved clearance snapshot or the
    /// explicit failure reason so linked edits block cleanly when partner
    /// validation cannot complete.
    pub fn with_mirror_snapshot_result(
        mut self,
        result: Result<LiveClearanceSnapshot, String>,
    ) -> Self {
        self.mirror_snapshot = match result {
            Ok(snapshot) => MirrorSnapshotState::Loaded(Box::new(snapshot)),
            Err(err) => MirrorSnapshotState::Unavailable(err),
        };
        self
    }

    /// Returns the partner clearance error message when loading the partner
    /// snapshot failed or its loaded snapshot lacks a resolved floor datum, or
    /// `None` otherwise.
    pub fn partner_validation_error(&self) -> Option<&str> {
        match &self.mirror_snapshot {
            MirrorSnapshotState::Unavailable(err) => Some(err.as_str()),
            MirrorSnapshotState::Loaded(snapshot)
                if snapshot.config.is_some() && snapshot.accepted_floor_z().is_none() =>
            {
                Some("partner enclosure floor datum is unavailable")
            }
            MirrorSnapshotState::Unset | MirrorSnapshotState::Loaded(_) => None,
        }
    }

    pub fn mirror(&self) -> Option<&MirrorPartner> {
        self.mirror.as_ref()
    }

    pub fn accepted_enclosure_height_mm(&self) -> Option<f64> {
        self.snapshot.accepted_enclosure_height_mm()
    }

    pub fn accepted_floor_z(&self) -> Option<f64> {
        self.snapshot.accepted_floor_z()
    }

    pub fn candidate_floor_z(&self, draft: &PlacementDraft) -> Option<f64> {
        if let Some(battery) = draft.battery()
            && self.snapshot.battery.as_ref() != Some(battery)
        {
            let mut mounts = Vec::new();
            let mut closure_mounts = Vec::new();
            for candidate in &draft.candidates {
                if let PlacementItem::Mount { mount, collection } = &candidate.item {
                    match collection {
                        MountCollection::Suspension => mounts.push(mount.clone()),
                        MountCollection::Closure => closure_mounts.push(mount.clone()),
                    }
                }
            }
            if let Some(fit) =
                self.snapshot
                    .solve_battery_fit_with_mounts(battery, &mounts, &closure_mounts)
            {
                return Some(fit.floor_z);
            }
        }
        self.accepted_floor_z()
    }

    /// Snaps a dragged or nudged gasket closure (screw or magnet) to the
    /// closest eligible closure site in the mount's own region (any region for
    /// hand-added closures), within the resolver's match tolerance
    /// (`<= 1e-2` normal / `<= 0.5` tangential).
    pub fn snap_closure_site(&self, mount_id: &str, point: Vec2) -> Option<Vec2> {
        let sites = &self.snapshot.closure_sites;
        if sites.is_empty() {
            return None;
        }
        let mount_region = self.snapshot.closure_regions.get(mount_id);
        let mut best: Option<(f64, Vec2)> = None;
        for (idx, site) in sites
            .iter()
            .enumerate()
            .filter(|(_, site)| mount_region.is_none_or(|region| site.region_id == *region))
        {
            let continues = |other: &MechanicalClosureSite, dir: f64| {
                other.region_id == site.region_id
                    && (other.tangent.x * site.tangent.x + other.tangent.y * site.tangent.y) > 0.99
                    && (other.center.x - (site.center.x + dir * site.tangent.x))
                        .hypot(other.center.y - (site.center.y + dir * site.tangent.y))
                        <= 0.1
            };
            let min_along = if idx > 0 && continues(&sites[idx - 1], -1.0) {
                -0.5
            } else {
                0.0
            };
            let max_along = if idx + 1 < sites.len() && continues(&sites[idx + 1], 1.0) {
                0.5
            } else {
                0.0
            };
            let dx = point.x - site.center.x;
            let dy = point.y - site.center.y;
            let along = (dx * site.tangent.x + dy * site.tangent.y).clamp(min_along, max_along);
            let snapped = add(site.center, scale(site.tangent, along));
            let dist = (point.x - snapped.x).hypot(point.y - snapped.y);
            if best.is_none_or(|(best_dist, _)| dist < best_dist) {
                best = Some((dist, snapped));
            }
        }
        best.map(|(_, snapped)| snapped)
    }

    /// Expands `rail` to fill the longest unobstructed span along its current
    /// straight perimeter run, stopping short of ports, keepouts, cutout holes,
    /// O-ring grooves, PCB contours, and partner obstacles.
    pub fn fill_rail_run(
        &mut self,
        draft: &PlacementDraft,
        rail: &ResolvedMagneticRail,
    ) -> Option<ResolvedMagneticRail> {
        let runs = straight_rail_runs(&rail.region_id, &self.snapshot.tracks);
        let (run, s_current) = current_straight_rail_run(rail, &runs)?;
        let (p0, t, n, line_len) = run.basis()?;
        let to_s = run.span / line_len;
        let wall = magnetic_min_wall(&self.snapshot).max(0.0);
        let clearance = self.snapshot.clearance.max(0.0);
        let min_len = match self.snapshot.closure_spec {
            Some(CaseClosureSpec::MagneticRails {
                min_segment_length_mm,
                ..
            }) => min_segment_length_mm,
            _ => 0.1,
        }
        .max(rail.channel_width)
        .max(0.1);
        if run.span + 1e-9 < min_len + 2.0 * wall {
            return None;
        }
        const INNER_ALLOWANCE: f64 = 0.002;
        let channel_offset = rail_channel_offset(rail);
        let signed_offset =
            (rail.channel_center.x - rail.at.x) * n.x + (rail.channel_center.y - rail.at.y) * n.y;
        let land_inner = signed_offset - wall - rail.channel_width / 2.0;
        let land_outer = land_inner + rail.land_width;
        let n_lo = land_inner + INNER_ALLOWANCE;
        let n_hi = land_outer - INNER_ALLOWANCE;
        let rail_floor = self
            .snapshot
            .magnetic_shell
            .as_ref()
            .map_or(rail.lower_z_band.0, |shell| {
                shell.floor.min(rail.lower_z_band.0)
            });
        let rail_z = (rail_floor, rail.upper_z_band.1);
        let mut blocked: Vec<(f64, f64)> = Vec::new();
        let add_poly = |blocked: &mut Vec<(f64, f64)>, poly: &[Vec2], pad_s: f64| {
            if let Some((s0, s1)) = clip_polygon_to_band(poly, p0, t, n, n_lo, n_hi) {
                blocked.push((s0 * to_s - pad_s, s1 * to_s + pad_s));
            }
        };
        let add_circle = |blocked: &mut Vec<(f64, f64)>, at: Vec2, r: f64, pad_s: f64| {
            let dx = at.x - p0.x;
            let dy = at.y - p0.y;
            let n_m = dx * n.x + dy * n.y;
            if n_m + r >= n_lo && n_m - r <= n_hi {
                let s_m = (dx * t.x + dy * t.y) * to_s;
                blocked.push((s_m - r - pad_s, s_m + r + pad_s));
            }
        };

        for (sibling, _) in draft.rails() {
            if sibling.id != rail.id
                && let Some(PlacementGeometry::MagneticRail(geom)) = Self::geometry_for_snapshot(
                    &self.snapshot,
                    &PlacementItem::MagneticRail {
                        rail: sibling.clone(),
                    },
                    "",
                )
            {
                add_poly(&mut blocked, &geom.land_footprint, wall);
            }
        }
        if self.snapshot.gasket_style != Some(GasketStyle::ORing) {
            for support in draft.supports() {
                if let Some(peer) = lower_peer(
                    &self.snapshot,
                    &DragTarget::GasketSupport {
                        support: support.clone(),
                    },
                ) {
                    for shape in &peer.shapes {
                        add_poly(&mut blocked, &shape.points, clearance);
                    }
                }
            }
        }
        let collections = draft.mount_collections();
        let draft_mounts = collections.iter().flat_map(|collection| {
            draft
                .mounts(*collection)
                .into_iter()
                .map(move |mount| (mount, *collection))
        });
        let kept_snapshot_mounts = self
            .snapshot
            .mounts
            .iter()
            .filter(|(_, collection)| !collections.contains(collection))
            .cloned();
        for (mount, collection) in draft_mounts.chain(kept_snapshot_mounts) {
            let magnet = is_magnet_mount(&self.snapshot, collection);
            let r = if magnet {
                magnet_pocket_geometry(&self.snapshot, &mount, "")
                    .map(|p| p.land_radius)
                    .unwrap_or(0.0)
            } else {
                mount_radius(&mount).unwrap_or(0.0)
            };
            if r > 0.0 {
                add_circle(
                    &mut blocked,
                    mount.at,
                    r,
                    if magnet { wall } else { clearance },
                );
            }
        }
        for keepout in &self.snapshot.keepouts {
            if !keepout.courtyard_only
                && keepout.owner != rail.id
                && keepout.z_range.0 < rail_z.1 - 1e-6
                && keepout.z_range.1 > rail_z.0 + 1e-6
            {
                if let Some((at, r)) = keepout.circle {
                    add_circle(&mut blocked, at, r, wall);
                } else {
                    add_poly(&mut blocked, &keepout.points, wall);
                }
            }
        }
        for hole in &self.snapshot.holes {
            add_poly(&mut blocked, hole, wall);
        }
        for ring in self
            .snapshot
            .base_rings
            .iter()
            .filter(|ring| !ring.hole && ring.points.len() >= 3)
        {
            add_poly(&mut blocked, &ring.points, wall);
        }
        if let Some(shell) = &self.snapshot.magnetic_shell {
            for hole in &shell.top_cutouts {
                add_poly(&mut blocked, hole, wall);
            }
            for groove in &shell.gasket_grooves {
                if groove.z < rail_z.1 - 1e-6 && groove.z + groove.height > rail_z.0 + 1e-6 {
                    add_poly(&mut blocked, &groove.points, wall);
                }
            }
        }

        let mut clear: Vec<(f64, f64)> =
            subtract_intervals(vec![(wall, run.span - wall)], &blocked)
                .into_iter()
                .filter(|(a, b)| b - a + 1e-9 >= min_len)
                .collect();
        let interval_dist = |a: f64, b: f64| {
            if s_current < a {
                a - s_current
            } else if s_current > b {
                s_current - b
            } else {
                0.0
            }
        };
        clear.sort_by(|&(a0, b0), &(a1, b1)| {
            let c0 = s_current >= a0 - 1e-6 && s_current <= b0 + 1e-6;
            let c1 = s_current >= a1 - 1e-6 && s_current <= b1 + 1e-6;
            c1.cmp(&c0)
                .then_with(|| interval_dist(a0, b0).total_cmp(&interval_dist(a1, b1)))
                .then_with(|| (b1 - a1).total_cmp(&(b0 - a0)))
        });

        let eval_span = |evaluator: &mut Self, lo: f64, hi: f64| -> Option<ResolvedMagneticRail> {
            let len = hi - lo;
            if len + 1e-9 < min_len {
                return None;
            }
            let cand = apply_rail_pose(rail, run, (lo + hi) / 2.0, len, channel_offset)?;
            evaluator
                .evaluate_item(draft, &PlacementItem::MagneticRail { rail: cand.clone() })
                .is_clear()
                .then_some(cand)
        };

        for (a, b) in clear {
            if let Some(full) = eval_span(self, a, b) {
                return Some(full);
            }
            let lo_center = a + min_len / 2.0;
            let hi_center = b - min_len / 2.0;
            if !lo_center.is_finite() || !hi_center.is_finite() || hi_center < lo_center {
                continue;
            }
            let preferred = s_current.clamp(lo_center, hi_center);
            let mut seed = eval_span(self, preferred - min_len / 2.0, preferred + min_len / 2.0)
                .map(|_| (preferred - min_len / 2.0, preferred + min_len / 2.0));
            if seed.is_none() {
                let steps = ((hi_center - lo_center) / 1.0).ceil().clamp(1.0, 256.0) as usize;
                let step = (hi_center - lo_center) / steps as f64;
                let mut candidates: Vec<f64> = (0..=steps)
                    .map(|idx| lo_center + step * idx as f64)
                    .collect();
                candidates.sort_by(|x, y| (x - s_current).abs().total_cmp(&(y - s_current).abs()));
                for center in candidates {
                    let lo = (center - min_len / 2.0).max(a);
                    let hi = (lo + min_len).min(b);
                    if eval_span(self, lo, hi).is_some() {
                        seed = Some((lo, hi));
                        break;
                    }
                }
            }
            let Some((mut best_lo, mut best_hi)) = seed else {
                continue;
            };
            let mut fail_lo = a;
            for _ in 0..12 {
                let mid = 0.5 * (best_lo + fail_lo);
                if eval_span(self, mid, best_hi).is_some() {
                    best_lo = mid;
                } else {
                    fail_lo = mid;
                }
            }
            let mut fail_hi = b;
            for _ in 0..12 {
                let mid = 0.5 * (best_hi + fail_hi);
                if eval_span(self, best_lo, mid).is_some() {
                    best_hi = mid;
                } else {
                    fail_hi = mid;
                }
            }
            if let Some(best) = eval_span(self, best_lo, best_hi) {
                return Some(best);
            }
        }
        None
    }

    /// Full-size preview geometry for `item` in this evaluator's board scope.
    pub fn geometry(&self, item: &PlacementItem) -> Option<PlacementGeometry> {
        Self::geometry_for_snapshot(&self.snapshot, item, &self.board_id)
    }

    fn geometry_for_snapshot(
        snapshot: &LiveClearanceSnapshot,
        item: &PlacementItem,
        board_id: &str,
    ) -> Option<PlacementGeometry> {
        match item {
            PlacementItem::MagneticRail { rail } => {
                magnetic_rail_geometry(snapshot, rail, board_id)
                    .map(PlacementGeometry::MagneticRail)
            }
            PlacementItem::Mount { mount, collection }
                if is_magnet_mount(snapshot, *collection) =>
            {
                magnet_pocket_geometry(snapshot, mount, board_id)
                    .map(PlacementGeometry::MagnetPocket)
            }
            PlacementItem::Mount { mount, collection } => {
                let outer_radius = mount_radius(mount)?;
                let bore_radius = mount.hole_diameter / 2.0;
                if !mount.at.is_finite() || !(bore_radius.is_finite() && bore_radius > 0.0) {
                    return None;
                }
                let z_band = valid_band(mount_z_band_for_snapshot(snapshot, mount, *collection))?;
                Some(PlacementGeometry::ScrewBore(ScrewBoreGeometry {
                    mount_id: mount.id.clone(),
                    board_id: board_id.to_owned(),
                    collection: *collection,
                    thread: ScrewThread::for_hole(mount.hole_diameter),
                    at: mount.at,
                    bore_radius,
                    outer_radius: outer_radius.max(bore_radius),
                    z_band,
                }))
            }
            PlacementItem::GasketSupport { support } => {
                let footprint = support_points(snapshot, support)?;
                let z_band = valid_band((support.z, support.z + support.thickness))?;
                let tadpole = tadpole_pin_geometry(snapshot, support);
                Some(PlacementGeometry::GasketSolid(GasketSolidGeometry {
                    support_id: support.id.clone(),
                    board_id: board_id.to_owned(),
                    at: support.at,
                    tangent: support.tangent,
                    normal: support.normal,
                    length: support.length,
                    width: support.width,
                    footprint,
                    z_band,
                    upper_z_band: snapshot.gasket_upper_z,
                    tadpole,
                }))
            }
            PlacementItem::Battery { battery } => {
                battery_proxy_geometry(snapshot, battery, board_id).map(PlacementGeometry::Battery)
            }
        }
    }

    /// Swaps a draft-moved battery into the snapshot: the cell itself, the
    /// solved `BatteryAndCable` keepout footprint + Z band, and floor-dependent
    /// `stack_range` / `magnetic_shell.{floor, roof, gasket_tower.z_band.0}`.
    fn swap_battery(
        &mut self,
        battery: MechanicalBattery,
    ) -> (
        SavedBatterySwap,
        Option<crate::mechanical::battery_fit::BatteryFitResult>,
    ) {
        let (points, z_range, fit) = battery_keepout_and_band(&self.snapshot, &battery);
        let keepout = (points.len() >= 3
            && points.iter().all(|point| point.is_finite())
            && z_range.0.is_finite()
            && z_range.1.is_finite()
            && z_range.1 > z_range.0)
            .then(|| {
                let bounds = points_bounds(&points);
                self.set_battery_keepout((points, bounds, z_range))
            })
            .flatten();
        let stack_range = self.snapshot.stack_range;
        let active_floor_z = self.snapshot.active_floor_z;
        let mut shell_floor = None;
        let mut shell_roof = None;
        let mut tower_floor = None;
        if let Some(fit) = &fit {
            if fit.floor_z.is_finite() {
                self.snapshot.active_floor_z = Some(fit.floor_z);
            }
            if fit.deepest_bottom_z.is_finite()
                && fit.enclosure_top_z.is_finite()
                && fit.enclosure_top_z > fit.deepest_bottom_z
            {
                self.snapshot.stack_range = (fit.deepest_bottom_z, fit.enclosure_top_z);
            }
            if let Some(shell) = self.snapshot.magnetic_shell.as_mut() {
                if fit.floor_z.is_finite() && fit.floor_z < shell.seam {
                    shell_floor = Some(shell.floor);
                    shell.floor = fit.floor_z;
                }
                if fit.enclosure_top_z.is_finite() && fit.enclosure_top_z > shell.seam {
                    shell_roof = Some(shell.roof);
                    shell.roof = fit.enclosure_top_z;
                }
                if let Some(tower) = shell.gasket_tower.as_mut()
                    && fit.floor_z.is_finite()
                    && fit.floor_z < tower.z_band.1
                {
                    tower_floor = Some(tower.z_band.0);
                    tower.z_band.0 = fit.floor_z;
                }
            }
        }
        (
            SavedBatterySwap {
                battery: self.snapshot.battery.replace(battery),
                keepout,
                stack_range,
                active_floor_z,
                shell_floor,
                shell_roof,
                tower_floor,
            },
            fit,
        )
    }

    fn restore_battery(&mut self, saved: SavedBatterySwap) {
        self.snapshot.battery = saved.battery;
        self.snapshot.stack_range = saved.stack_range;
        self.snapshot.active_floor_z = saved.active_floor_z;
        if let Some(shell) = self.snapshot.magnetic_shell.as_mut() {
            if let Some(floor) = saved.shell_floor {
                shell.floor = floor;
            }
            if let Some(roof) = saved.shell_roof {
                shell.roof = roof;
            }
            if let (Some(floor), Some(tower)) = (saved.tower_floor, shell.gasket_tower.as_mut()) {
                tower.z_band.0 = floor;
            }
        }
        if let Some(keepout) = saved.keepout {
            self.set_battery_keepout(keepout);
        }
    }

    /// Replaces the battery keepout's footprint and Z band, returning the previous one.
    fn set_battery_keepout(
        &mut self,
        (points, bounds, z_range): KeepoutFootprint,
    ) -> Option<KeepoutFootprint> {
        let entry = self
            .snapshot
            .keepouts
            .iter_mut()
            .find(|entry| entry.kind == KeepoutKind::BatteryAndCable)?;
        Some((
            std::mem::replace(&mut entry.points, points),
            std::mem::replace(&mut entry.bounds, bounds),
            std::mem::replace(&mut entry.z_range, z_range),
        ))
    }

    fn draft_materializes_unauthored_closures(
        &self,
        draft: &PlacementDraft,
        extra_item: Option<&PlacementItem>,
    ) -> bool {
        let Some(cfg) = self.snapshot.config.as_ref() else {
            return false;
        };
        if cfg.has_authored_closure_mounts()
            || !matches!(
                cfg.architecture,
                EnclosureArchitecture::Rigid { .. } | EnclosureArchitecture::Tray { .. }
            )
        {
            return false;
        }
        let accepted_count = self
            .snapshot
            .mounts
            .iter()
            .filter(|(_, collection)| *collection == MountCollection::Closure)
            .count();
        let draft_count = draft
            .candidates
            .iter()
            .filter(|c| {
                matches!(
                    c.item,
                    PlacementItem::Mount {
                        collection: MountCollection::Closure,
                        ..
                    }
                )
            })
            .count();
        let accepted_contains = |mount: &Mount| {
            self.snapshot.mounts.iter().any(|(accepted, collection)| {
                *collection == MountCollection::Closure && accepted == mount
            })
        };
        let draft_differs = draft_count != accepted_count
            || draft.candidates.iter().any(|c| match &c.item {
                PlacementItem::Mount {
                    mount,
                    collection: MountCollection::Closure,
                } => !accepted_contains(mount),
                _ => false,
            });
        draft_differs
            || matches!(
                extra_item,
                Some(PlacementItem::Mount {
                    mount,
                    collection: MountCollection::Closure,
                }) if !accepted_contains(mount)
            )
    }

    fn swap_draft_peers(&mut self, draft: &PlacementDraft) -> SavedDraftPeerSwap {
        let collections = draft.mount_collections();
        let mut mounts: Vec<(Mount, MountCollection)> = self
            .snapshot
            .mounts
            .iter()
            .filter(|(_, collection)| !collections.contains(collection))
            .cloned()
            .collect();
        for collection in &collections {
            mounts.extend(
                draft
                    .mounts(*collection)
                    .into_iter()
                    .map(|mount| (mount, *collection)),
            );
        }
        let draft_supports: Vec<MechanicalGasketSupport> = draft.supports().cloned().collect();
        // Mounts the draft removed or re-collected keep their old
        // `ExistingHardware` keepouts; those are no longer obstacles.
        let retired_mounts: Vec<String> = self
            .snapshot
            .mounts
            .iter()
            .map(|(mount, _)| mount.id.clone())
            .filter(|id| !mounts.iter().any(|(mount, _)| mount.id == *id))
            .collect();
        let saved_mounts = std::mem::replace(&mut self.snapshot.mounts, mounts);
        let saved_supports = (!draft_supports.is_empty())
            .then(|| std::mem::replace(&mut self.snapshot.supports, draft_supports));
        let draft_rails: Vec<ResolvedMagneticRail> =
            draft.rails().map(|(rail, _)| rail.clone()).collect();
        let saved_rails = std::mem::replace(&mut self.snapshot.magnetic_rails, draft_rails);
        SavedDraftPeerSwap {
            mounts: saved_mounts,
            supports: saved_supports,
            magnetic_rails: saved_rails,
            retired_mounts,
        }
    }

    fn restore_draft_peers(&mut self, saved: SavedDraftPeerSwap) {
        self.snapshot.mounts = saved.mounts;
        self.snapshot.magnetic_rails = saved.magnetic_rails;
        if let Some(supports) = saved.supports {
            self.snapshot.supports = supports;
        }
    }

    fn controller_centroids(&self) -> Vec<Vec2> {
        let mut seen = BTreeSet::new();
        let mut centers = Vec::new();
        for entry in &self.snapshot.keepouts {
            if self
                .labels
                .owner(&entry.owner)
                .is_some_and(|owner| owner.controller)
                && !entry.points.is_empty()
                && seen.insert(entry.owner.clone())
            {
                let inv = 1.0 / entry.points.len() as f64;
                centers.push(Vec2 {
                    x: entry.points.iter().map(|p| p.x).sum::<f64>() * inv,
                    y: entry.points.iter().map(|p| p.y).sum::<f64>() * inv,
                });
            }
        }
        centers
    }

    /// Evaluates feasible candidate placements against draft peers and full
    /// draft validation (Plan 09 Phase 3A/3B), returning ranked candidates only
    /// when both the battery and all previously clear draft/partner items remain valid.
    pub fn find_best_battery_placement(
        &mut self,
        draft: &PlacementDraft,
        options: &BatterySearchOptions,
        known_cable_route: Option<crate::mechanical::battery_search::KnownCableRouteOracle<'_>>,
    ) -> BatterySearchOutcome {
        let baseline_blocked_peers: BTreeSet<String> = self
            .evaluate_draft(draft)
            .into_iter()
            .filter(|eval| eval.item_id != BATTERY_ITEM_ID && !eval.is_clear())
            .map(|eval| eval.item_id)
            .collect();

        const MAX_FULL_DRAFT_ROUNDS: usize = 3;
        let mut excluded: HashSet<CandidateKey> = HashSet::new();
        let mut total_stats = BatterySearchStats::default();
        let mut validated = Vec::new();

        for _ in 0..MAX_FULL_DRAFT_ROUNDS {
            let peer_swap = self.swap_draft_peers(draft);
            let outcome = match (
                self.snapshot.config.as_ref(),
                self.snapshot.battery_fit_context.as_ref(),
            ) {
                (Some(config), Some(fit_ctx)) => {
                    let outer_contours = if !self.snapshot.structural.is_empty() {
                        &self.snapshot.structural
                    } else if !self.snapshot.outer.is_empty() {
                        &self.snapshot.outer
                    } else {
                        &self.snapshot.base_rings
                    };
                    let (mounts, closure_mounts) =
                        split_mounts_by_collection(&self.snapshot.mounts);
                    let controllers = self.controller_centroids();
                    let ctx = BatteryFitContext {
                        config,
                        nominal_floor_z: fit_ctx.nominal_floor_z,
                        occupied_floor_z: fit_ctx.occupied_floor_z,
                        min_pocket_floor_mm: fit_ctx.min_pocket_floor_mm,
                        board_contours: &self.snapshot.base_rings,
                        base_board_contours: fit_ctx.base_board_contours.as_deref(),
                        frame_bounds: fit_ctx.frame_bounds,
                        outer_contours,
                        mounts: &mounts,
                        closure_mounts: &closure_mounts,
                        gasket_mode: crate::mechanical::gasket::GasketSpec::of(
                            &config.architecture,
                        )
                        .is_some(),
                        occupied_bands: &fit_ctx.occupied_bands,
                    };
                    let query = SnapshotQueryIgnoringRetired {
                        snapshot: &self.snapshot,
                        retired: &peer_swap.retired_mounts,
                    };
                    search_best_battery_placement_excluding(
                        &ctx,
                        &query,
                        options,
                        &controllers,
                        known_cable_route,
                        &excluded,
                    )
                }
                _ => BatterySearchOutcome {
                    best: None,
                    finalists: Vec::new(),
                    stats: Default::default(),
                },
            };
            self.restore_draft_peers(peer_swap);

            total_stats.coarse_positions_tested += outcome.stats.coarse_positions_tested;
            total_stats.refined_positions_tested += outcome.stats.refined_positions_tested;
            total_stats.exact_solves += outcome.stats.exact_solves;

            if outcome.finalists.is_empty() {
                break;
            }
            for cand in outcome.finalists {
                excluded.insert(battery_candidate_key(&cand.battery));
                let mut candidate_draft = draft.clone();
                candidate_draft.place(PlacementItem::Battery {
                    battery: cand.battery.clone(),
                });
                let evals = self.evaluate_draft(&candidate_draft);
                let battery_clear = evals
                    .iter()
                    .find(|eval| eval.item_id == BATTERY_ITEM_ID)
                    .is_some_and(PlacementEvaluation::is_clear);
                let peers_clear = evals.iter().all(|eval| {
                    eval.item_id == BATTERY_ITEM_ID
                        || eval.is_clear()
                        || baseline_blocked_peers.contains(&eval.item_id)
                });
                if battery_clear && peers_clear {
                    validated.push(cand);
                }
            }
            if !validated.is_empty() {
                break;
            }
        }
        total_stats.feasible_candidates = validated.len();
        let best = validated.first().cloned();
        BatterySearchOutcome {
            best,
            finalists: validated,
            stats: total_stats,
        }
    }

    /// Starts an incremental off-pointer height-map job at the active battery's
    /// locked yaw and local exit across `snapshot.base_rings`.
    pub fn start_battery_height_map(
        &self,
        draft: &PlacementDraft,
        resolution: HeightMapResolution,
    ) -> Option<BatteryHeightMapJob> {
        let battery = draft.battery()?;
        let accepted_height_mm = self.snapshot.accepted_enclosure_height_mm()?;
        Some(BatteryHeightMapJob::new(
            &self.snapshot.base_rings,
            battery.clone(),
            accepted_height_mm,
            resolution,
        ))
    }

    /// Advances `job` by up to `max_samples` centers against the draft's current
    /// peer mounts/supports/rails and returns `true` while batches remain.
    pub fn step_battery_height_map(
        &mut self,
        draft: &PlacementDraft,
        job: &mut BatteryHeightMapJob,
        max_samples: usize,
    ) -> bool {
        let accepted_height_mm = job.accepted_height_mm();
        let peer_swap = self.swap_draft_peers(draft);
        let base_swapped_mounts = self.snapshot.mounts.clone();
        let orig_stack_range = self.snapshot.stack_range;
        let orig_active_floor_z = self.snapshot.active_floor_z;
        let orig_shell_floor = self.snapshot.magnetic_shell.as_ref().map(|s| s.floor);
        let orig_shell_roof = self.snapshot.magnetic_shell.as_ref().map(|s| s.roof);
        let orig_tower_floor = self
            .snapshot
            .magnetic_shell
            .as_ref()
            .and_then(|s| s.gasket_tower.as_ref().map(|t| t.z_band.0));
        let (mounts, closure_mounts) = split_mounts_by_collection(&base_swapped_mounts);
        let retired = &peer_swap.retired_mounts;
        let more = if self.snapshot.config.is_some() && self.snapshot.battery_fit_context.is_some()
        {
            job.step_batch(max_samples, |cand| {
                let (config, fit_ctx) = match (
                    self.snapshot.config.as_ref(),
                    self.snapshot.battery_fit_context.as_ref(),
                ) {
                    (Some(c), Some(f)) => (c, f),
                    _ => return HeightMapSampleKind::Blocked,
                };
                let outer_contours = if !self.snapshot.structural.is_empty() {
                    &self.snapshot.structural
                } else if !self.snapshot.outer.is_empty() {
                    &self.snapshot.outer
                } else {
                    &self.snapshot.base_rings
                };
                let ctx = BatteryFitContext {
                    config,
                    nominal_floor_z: fit_ctx.nominal_floor_z,
                    occupied_floor_z: fit_ctx.occupied_floor_z,
                    min_pocket_floor_mm: fit_ctx.min_pocket_floor_mm,
                    board_contours: &self.snapshot.base_rings,
                    base_board_contours: fit_ctx.base_board_contours.as_deref(),
                    frame_bounds: fit_ctx.frame_bounds,
                    outer_contours,
                    mounts: &mounts,
                    closure_mounts: &closure_mounts,
                    gasket_mode: crate::mechanical::gasket::GasketSpec::of(&config.architecture)
                        .is_some(),
                    occupied_bands: &fit_ctx.occupied_bands,
                };
                let fit = {
                    let query = SnapshotQueryIgnoringRetired {
                        snapshot: &self.snapshot,
                        retired,
                    };
                    solve_battery_fit(&ctx, Some(cand), &query)
                };
                let has_extra_blocker = {
                    if let Some(config) = self.snapshot.config.as_ref() {
                        let pcb_bottom = self.snapshot.pcb_bottom;
                        if fit.floor_z.is_finite() {
                            self.snapshot.active_floor_z = Some(fit.floor_z);
                            for (mount, collection) in &mut self.snapshot.mounts {
                                adjust_mount_for_floor(
                                    mount,
                                    *collection,
                                    config,
                                    pcb_bottom,
                                    fit.floor_z,
                                );
                            }
                        }
                        if fit.deepest_bottom_z.is_finite()
                            && fit.enclosure_top_z.is_finite()
                            && fit.enclosure_top_z > fit.deepest_bottom_z
                        {
                            self.snapshot.stack_range = (fit.deepest_bottom_z, fit.enclosure_top_z);
                        }
                        if let Some(shell) = self.snapshot.magnetic_shell.as_mut() {
                            if fit.floor_z.is_finite() && fit.floor_z < shell.seam {
                                shell.floor = fit.floor_z;
                            }
                            if fit.enclosure_top_z.is_finite() && fit.enclosure_top_z > shell.seam {
                                shell.roof = fit.enclosure_top_z;
                            }
                            if let Some(tower) = shell.gasket_tower.as_mut()
                                && fit.floor_z.is_finite()
                                && fit.floor_z < tower.z_band.1
                            {
                                tower.z_band.0 = fit.floor_z;
                            }
                        }
                    }
                    let hits = evaluate(
                        &self.snapshot,
                        &DragTarget::Battery {
                            battery: cand.clone(),
                        },
                        &[],
                    );
                    self.snapshot.mounts.clone_from(&base_swapped_mounts);
                    self.snapshot.stack_range = orig_stack_range;
                    self.snapshot.active_floor_z = orig_active_floor_z;
                    if let Some(shell) = self.snapshot.magnetic_shell.as_mut() {
                        if let Some(floor) = orig_shell_floor {
                            shell.floor = floor;
                        }
                        if let Some(roof) = orig_shell_roof {
                            shell.roof = roof;
                        }
                        if let (Some(floor), Some(tower)) =
                            (orig_tower_floor, shell.gasket_tower.as_mut())
                        {
                            tower.z_band.0 = floor;
                        }
                    }
                    hits.iter().any(|hit| {
                        !hit.near
                            && !(hit.kind == LiveBlockerKind::Component
                                && retired.contains(&hit.blocker_id))
                    })
                };
                classify_fit(&fit, has_extra_blocker, accepted_height_mm)
            })
        } else {
            false
        };
        self.restore_draft_peers(peer_swap);
        more
    }

    /// Projects the contextual vertical cross section for the active battery item.
    pub fn project_battery_section(
        &self,
        draft: &PlacementDraft,
        evaluation: &PlacementEvaluation,
    ) -> Option<BatteryVerticalSection> {
        project_battery_section(
            &self.snapshot,
            draft,
            evaluation,
            evaluation.battery_fit.as_ref(),
            &|owner_id, kind| {
                let label = self.labels.owner(owner_id);
                match kind {
                    KeepoutKind::HotswapSocket => {
                        label.and_then(|o| o.name.as_deref()).map_or_else(
                            || format!("hotswap socket ({owner_id})"),
                            |n| format!("{n} ({owner_id})"),
                        )
                    }
                    KeepoutKind::SwitchPin
                    | KeepoutKind::SwitchHousing
                    | KeepoutKind::SwitchCutout => {
                        format!("switch ({owner_id})")
                    }
                    KeepoutKind::PortAccessCorridor => label
                        .and_then(|o| o.port.clone())
                        .unwrap_or_else(|| "port opening".to_owned()),
                    KeepoutKind::Stabilizer => format!("stabilizer ({owner_id})"),
                    KeepoutKind::ComponentBody | KeepoutKind::ModuleVolume => {
                        if label.is_some_and(|o| o.controller) {
                            format!("controller ({owner_id})")
                        } else {
                            label
                                .and_then(|o| o.name.clone())
                                .unwrap_or_else(|| owner_id.to_owned())
                        }
                    }
                    KeepoutKind::ExistingHardware => format!("hardware ({owner_id})"),
                    KeepoutKind::KeycapEnvelope => format!("keycap ({owner_id})"),
                    KeepoutKind::BatteryAndCable => "battery".to_owned(),
                }
            },
        )
    }

    /// Evaluates every draft item against the snapshot and its draft siblings.
    pub fn evaluate_draft(&mut self, draft: &PlacementDraft) -> Vec<PlacementEvaluation> {
        let closures_materializing = self.draft_materializes_unauthored_closures(draft, None);
        draft
            .candidates
            .iter()
            .map(|candidate| {
                self.evaluate_item_inner(draft, &candidate.item, closures_materializing)
            })
            .collect()
    }

    /// Evaluates `item` (typically the one under the pointer) against the
    /// snapshot keepouts and walls and the draft's other items. The draft is
    /// swapped into the snapshot for the call: no keepout clone per move.
    pub fn evaluate_item(
        &mut self,
        draft: &PlacementDraft,
        item: &PlacementItem,
    ) -> PlacementEvaluation {
        let closures_materializing = self.draft_materializes_unauthored_closures(draft, Some(item));
        self.evaluate_item_inner(draft, item, closures_materializing)
    }

    fn evaluate_item_inner(
        &mut self,
        draft: &PlacementDraft,
        item: &PlacementItem,
        closures_materializing: bool,
    ) -> PlacementEvaluation {
        let materializing_linked_rigid_closure = closures_materializing
            && matches!(
                item,
                PlacementItem::Mount {
                    collection: MountCollection::Closure,
                    ..
                }
            );
        let peer_swap = self.swap_draft_peers(draft);
        let swapped = draft
            .battery()
            .filter(|battery| self.snapshot.battery.as_ref() != Some(*battery))
            .map(|battery| self.swap_battery(battery.clone()));
        let (saved_battery, swapped_fit) = match swapped {
            Some((saved, fit)) => (Some(saved), fit),
            None => (None, None),
        };
        let candidate_floor_z = swapped_fit
            .as_ref()
            .map(|fit| fit.floor_z)
            .or_else(|| self.snapshot.accepted_floor_z());
        if let (Some(config), Some(floor_z)) = (self.snapshot.config.as_ref(), candidate_floor_z) {
            let pcb_bottom = self.snapshot.pcb_bottom;
            for (mount, collection) in &mut self.snapshot.mounts {
                adjust_mount_for_floor(mount, *collection, config, pcb_bottom, floor_z);
            }
        }
        let mut adjusted_item;
        let eval_item =
            if let (PlacementItem::Mount { collection, .. }, Some(config), Some(floor_z)) =
                (item, self.snapshot.config.as_ref(), candidate_floor_z)
            {
                adjusted_item = item.clone();
                if let PlacementItem::Mount {
                    mount: adjusted_mount,
                    ..
                } = &mut adjusted_item
                {
                    adjust_mount_for_floor(
                        adjusted_mount,
                        *collection,
                        config,
                        self.snapshot.pcb_bottom,
                        floor_z,
                    );
                }
                &adjusted_item
            } else {
                item
            };
        let hits = evaluate(&self.snapshot, &eval_item.drag_target(), &[]);
        let mut obstacles: Vec<PlacementObstacle> = hits
            .into_iter()
            .filter(|hit| {
                !(hit.kind == LiveBlockerKind::Component
                    && peer_swap.retired_mounts.contains(&hit.blocker_id))
            })
            .map(|hit| {
                Self::attribute_on(&self.labels, &self.snapshot, &self.board_id, eval_item, hit)
            })
            .collect();
        let (geometry, battery_fit) = match eval_item {
            PlacementItem::Battery { battery } => {
                let fit = self.snapshot.solve_battery_fit(battery);
                let geom = battery_proxy_geometry_with_fit(
                    &self.snapshot,
                    battery,
                    &self.board_id,
                    fit.as_ref(),
                )
                .map(PlacementGeometry::Battery);
                if let Some(fit) = &fit {
                    Self::append_battery_fit_obstacles(
                        &self.labels,
                        &self.snapshot,
                        &self.board_id,
                        eval_item,
                        battery,
                        fit,
                        &mut obstacles,
                    );
                }
                (geom, fit)
            }
            _ => (
                Self::geometry_for_snapshot(&self.snapshot, eval_item, &self.board_id),
                None,
            ),
        };
        if let (
            PlacementItem::Mount { mount, collection },
            Some(PlacementGeometry::ScrewBore(bore)),
        ) = (eval_item, &geometry)
        {
            if *collection == MountCollection::Closure
                && let Some(hit) = Self::pcb_hit_on(&self.snapshot, mount, bore)
            {
                obstacles.push(hit);
            }
            Self::kernel_center_checks_on(&self.snapshot, mount, &mut obstacles);
        }
        // Moving any active mount onto the battery envelope must attribute the
        // blocking conflict to that moved mount regardless of boss Z span.
        if let PlacementItem::Mount { mount, .. } = eval_item
            && let Some(hit) = Self::mount_battery_access_obstacle(
                &self.snapshot,
                mount,
                &obstacles,
                swapped_fit.as_ref(),
            )
        {
            obstacles.push(hit);
        }
        if let Some(saved) = saved_battery {
            self.restore_battery(saved);
        }
        self.restore_draft_peers(peer_swap);
        let partner_source = if materializing_linked_rigid_closure {
            eval_item
        } else {
            item
        };
        let mut partner_geometry = None;
        if let Some(mirror) = self.mirror.as_ref()
            && let Some(mut mirrored_item) = mirror.project_for_partner(partner_source)
        {
            match &mut self.mirror_snapshot {
                MirrorSnapshotState::Loaded(partner_snapshot)
                    if (partner_snapshot.config.is_some()
                        || materializing_linked_rigid_closure)
                        && partner_snapshot.accepted_floor_z().is_none() =>
                {
                    obstacles.push(PlacementObstacle {
                        blocker_id: "partner-clearance-unavailable".into(),
                        kind: PlacementObstacleKind::CaseWall,
                        label: partner_unavailable_label(
                            "partner enclosure floor datum is unavailable",
                        ),
                        deficit_mm: 1.0,
                        near: false,
                        qualitative: true,
                        marker_pose: MarkerPose {
                            at: item.at(),
                            z: self.snapshot.pcb_bottom,
                        },
                    });
                }
                MirrorSnapshotState::Loaded(partner_snapshot) => {
                    if !materializing_linked_rigid_closure {
                        align_mirrored_item_to_snapshot(partner_snapshot, &mut mirrored_item);
                    }
                    let prev_materialize = partner_snapshot.materialize_closure_span;
                    if materializing_linked_rigid_closure {
                        partner_snapshot.materialize_closure_span = true;
                    }
                    let partner_hits =
                        evaluate(partner_snapshot, &mirrored_item.drag_target(), &[]);
                    let mut partner_obstacles = Vec::new();
                    for hit in partner_hits {
                        let mut obstacle = Self::attribute_on(
                            &self.labels,
                            partner_snapshot,
                            &mirror.instance_id,
                            &mirrored_item,
                            hit,
                        );
                        obstacle.label = format!("Partner half · {}", obstacle.label);
                        partner_obstacles.push(obstacle);
                    }
                    let geometry = Self::geometry_for_snapshot(
                        partner_snapshot,
                        &mirrored_item,
                        &mirror.instance_id,
                    );
                    if let (
                        PlacementItem::Mount { mount, collection },
                        Some(PlacementGeometry::ScrewBore(bore)),
                    ) = (&mirrored_item, &geometry)
                    {
                        let mut partner_extra = Vec::new();
                        if *collection == MountCollection::Closure
                            && let Some(hit) = Self::pcb_hit_on(partner_snapshot, mount, bore)
                        {
                            partner_extra.push(hit);
                        }
                        Self::kernel_center_checks_on(partner_snapshot, mount, &mut partner_extra);
                        for mut obstacle in partner_extra {
                            obstacle.label = format!("Partner half · {}", obstacle.label);
                            partner_obstacles.push(obstacle);
                        }
                    }
                    if let PlacementItem::Mount { mount, .. } = &mirrored_item
                        && let Some(mut battery_hit) = Self::mount_battery_access_obstacle(
                            partner_snapshot,
                            mount,
                            &partner_obstacles,
                            None,
                        )
                    {
                        battery_hit.label = format!("Partner half · {}", battery_hit.label);
                        partner_obstacles.push(battery_hit);
                    }
                    if materializing_linked_rigid_closure
                        && let (
                            PlacementItem::Mount {
                                mount: mirrored_mount,
                                collection: MountCollection::Closure,
                            },
                            Some(partner_floor_z),
                        ) = (&mirrored_item, partner_snapshot.accepted_floor_z())
                        && (mirrored_mount.kind == MountKind::Boss
                            || matches!(
                                item,
                                PlacementItem::Mount { mount, .. }
                                    if mount.kind == MountKind::Boss
                            ))
                    {
                        let (_, partner_top) = crate::mechanical::keepouts::closure_boss_span(
                            mirrored_mount,
                            partner_floor_z,
                        );
                        let mismatch = partner_top - partner_snapshot.plate_bottom;
                        if mismatch.is_finite() && mismatch.abs() > 1e-4 {
                            let delta = mismatch.abs();
                            let formatted = if delta < 0.1 {
                                format!("{delta:.2}")
                            } else {
                                format!("{delta:.1}")
                            };
                            let label = if mismatch > 0.0 {
                                format!(
                                    "Partner half · shared closure boss overshoots plate by {formatted} mm"
                                )
                            } else {
                                format!(
                                    "Partner half · shared closure boss falls {formatted} mm short of plate"
                                )
                            };
                            partner_obstacles.push(PlacementObstacle {
                                blocker_id: "partner-closure-height".into(),
                                kind: PlacementObstacleKind::CaseWall,
                                label,
                                deficit_mm: delta.max(1e-3),
                                near: false,
                                qualitative: true,
                                marker_pose: MarkerPose {
                                    at: mirrored_mount.at,
                                    z: partner_top,
                                },
                            });
                        }
                    }
                    partner_snapshot.materialize_closure_span = prev_materialize;
                    obstacles.extend(partner_obstacles);
                    partner_geometry = geometry;
                }
                MirrorSnapshotState::Unavailable(reason) => {
                    obstacles.push(PlacementObstacle {
                        blocker_id: "partner-clearance-unavailable".into(),
                        kind: PlacementObstacleKind::CaseWall,
                        label: partner_unavailable_label(reason),
                        deficit_mm: 1.0,
                        near: false,
                        qualitative: true,
                        marker_pose: MarkerPose {
                            at: item.at(),
                            z: self.snapshot.pcb_bottom,
                        },
                    });
                }
                MirrorSnapshotState::Unset => {
                    align_mirrored_item_to_snapshot(&self.snapshot, &mut mirrored_item);
                    partner_geometry = Self::geometry_for_snapshot(
                        &self.snapshot,
                        &mirrored_item,
                        &mirror.instance_id,
                    );
                }
            }
        }
        let mirrored = partner_geometry;
        obstacles.sort_by(|a, b| {
            b.deficit_mm
                .total_cmp(&a.deficit_mm)
                .then_with(|| a.blocker_id.cmp(&b.blocker_id))
        });
        PlacementEvaluation {
            item_id: item.id().to_owned(),
            geometry,
            obstacles,
            mirrored,
            battery_fit,
        }
    }

    fn append_battery_fit_obstacles(
        labels: &ObstacleLabels,
        snapshot: &LiveClearanceSnapshot,
        board_id: &str,
        item: &PlacementItem,
        battery: &MechanicalBattery,
        fit: &BatteryFitResult,
        obstacles: &mut Vec<PlacementObstacle>,
    ) {
        let z_mid = (fit.physical_z_band.0 + fit.physical_z_band.1) / 2.0;
        for finding in &fit.findings {
            match &finding.reason {
                BatteryBlockReason::PocketFloor {
                    stock_mm,
                    required_mm,
                } => {
                    let measured = stock_mm.is_finite();
                    let deficit_mm = if measured {
                        (required_mm - stock_mm).max(1e-3)
                    } else {
                        required_mm.max(1.0)
                    };
                    obstacles.push(PlacementObstacle {
                        blocker_id: "pocket-floor".into(),
                        kind: PlacementObstacleKind::CaseWall,
                        label: "pocket floor".into(),
                        deficit_mm,
                        near: false,
                        qualitative: !measured,
                        marker_pose: MarkerPose {
                            at: battery.at,
                            z: fit.floor_z,
                        },
                    });
                }
                BatteryBlockReason::WeightOverlap {
                    weight_id,
                    exposed,
                    fastener_overlap,
                    remaining_web_mm,
                    required_mm,
                } => {
                    let measured = *exposed
                        && !*fastener_overlap
                        && remaining_web_mm.is_finite()
                        && *remaining_web_mm < *required_mm;
                    let deficit_mm = if measured {
                        (required_mm - remaining_web_mm).max(1e-3)
                    } else {
                        required_mm.max(1.0)
                    };
                    let label = if *fastener_overlap {
                        format!("weight bay {weight_id} fasteners")
                    } else {
                        format!("weight bay {weight_id}")
                    };
                    obstacles.push(PlacementObstacle {
                        blocker_id: format!("weight:{weight_id}"),
                        kind: PlacementObstacleKind::CaseWall,
                        label,
                        deficit_mm,
                        near: false,
                        qualitative: !measured,
                        marker_pose: MarkerPose {
                            at: battery.at,
                            z: fit.floor_z,
                        },
                    });
                }
                BatteryBlockReason::BadgeOverlap {
                    badge_id,
                    remaining_web_mm,
                    required_mm,
                } => {
                    let measured = remaining_web_mm.is_finite();
                    let deficit_mm = if measured {
                        (required_mm - remaining_web_mm).max(1e-3)
                    } else {
                        required_mm.max(1.0)
                    };
                    obstacles.push(PlacementObstacle {
                        blocker_id: format!("badge:{badge_id}"),
                        kind: PlacementObstacleKind::CaseWall,
                        label: format!("bottom badge {badge_id}"),
                        deficit_mm,
                        near: false,
                        qualitative: !measured,
                        marker_pose: MarkerPose {
                            at: battery.at,
                            z: fit.floor_z,
                        },
                    });
                }
                BatteryBlockReason::ClosureReach(message) => {
                    obstacles.push(PlacementObstacle {
                        blocker_id: "closure-reach".into(),
                        kind: PlacementObstacleKind::CaseWall,
                        label: message.clone(),
                        deficit_mm: 1.0,
                        near: false,
                        qualitative: true,
                        marker_pose: MarkerPose {
                            at: battery.at,
                            z: fit.floor_z,
                        },
                    });
                }
                BatteryBlockReason::SandwichLayer(layer_id) => {
                    let deficit_mm = finding
                        .suggestion
                        .as_ref()
                        .map_or(1.0, |s| s.additional_mm.max(1e-3));
                    obstacles.push(PlacementObstacle {
                        blocker_id: format!("sandwich-layer:{layer_id}"),
                        kind: PlacementObstacleKind::CaseWall,
                        label: format!("sandwich layer {layer_id}"),
                        deficit_mm,
                        near: false,
                        qualitative: true,
                        marker_pose: MarkerPose {
                            at: battery.at,
                            z: z_mid,
                        },
                    });
                }
                BatteryBlockReason::SandwichOccupiedLayer(layer_id) => {
                    let deficit_mm = finding
                        .suggestion
                        .as_ref()
                        .map_or(1.0, |s| s.additional_mm.max(1e-3));
                    obstacles.push(PlacementObstacle {
                        blocker_id: format!("sandwich-layer:{layer_id}"),
                        kind: PlacementObstacleKind::CaseWall,
                        label: format!("Solid layer '{layer_id}' intersects PCB or components"),
                        deficit_mm,
                        near: false,
                        qualitative: true,
                        marker_pose: MarkerPose {
                            at: battery.at,
                            z: z_mid,
                        },
                    });
                }
                BatteryBlockReason::BelowBottom => {
                    let deficit_mm = (fit.deepest_bottom_z - fit.physical_z_band.0).max(1e-3);
                    obstacles.push(PlacementObstacle {
                        blocker_id: "sandwich-bottom".into(),
                        kind: PlacementObstacleKind::CaseWall,
                        label: "case bottom".into(),
                        deficit_mm,
                        near: false,
                        qualitative: false,
                        marker_pose: MarkerPose {
                            at: battery.at,
                            z: fit.deepest_bottom_z,
                        },
                    });
                }
                BatteryBlockReason::InvalidDatums => {
                    obstacles.push(PlacementObstacle {
                        blocker_id: "datums".into(),
                        kind: PlacementObstacleKind::CaseWall,
                        label: "enclosure stack datums".into(),
                        deficit_mm: 1.0,
                        near: false,
                        qualitative: true,
                        marker_pose: MarkerPose {
                            at: battery.at,
                            z: fit.floor_z,
                        },
                    });
                }
                BatteryBlockReason::Containment
                | BatteryBlockReason::ExitContainment
                | BatteryBlockReason::CableContainment
                | BatteryBlockReason::PocketContainment => {
                    if !obstacles.iter().any(|o| {
                        !o.near
                            && matches!(
                                o.kind,
                                PlacementObstacleKind::CaseWall
                                    | PlacementObstacleKind::CaseExterior
                                    | PlacementObstacleKind::CutoutHole
                            )
                    }) {
                        obstacles.push(PlacementObstacle {
                            blocker_id: "case-wall".into(),
                            kind: PlacementObstacleKind::CaseWall,
                            label: "case wall".into(),
                            deficit_mm: 1.0,
                            near: false,
                            qualitative: true,
                            marker_pose: MarkerPose {
                                at: battery.at,
                                z: z_mid,
                            },
                        });
                    }
                }
                BatteryBlockReason::InvalidDimensions => {
                    obstacles.push(PlacementObstacle {
                        blocker_id: "battery-dimensions".into(),
                        kind: PlacementObstacleKind::CaseWall,
                        label: "invalid battery dimensions".into(),
                        deficit_mm: 1.0,
                        near: false,
                        qualitative: true,
                        marker_pose: MarkerPose {
                            at: battery.at,
                            z: 0.0,
                        },
                    });
                }
                BatteryBlockReason::MountOverlap(mount_id) => {
                    if !obstacles
                        .iter()
                        .any(|o| !o.near && o.blocker_id == *mount_id)
                    {
                        obstacles.push(PlacementObstacle {
                            blocker_id: mount_id.clone(),
                            kind: PlacementObstacleKind::SiblingMount,
                            label: "screw mount".into(),
                            deficit_mm: 1.0,
                            near: false,
                            qualitative: true,
                            marker_pose: MarkerPose {
                                at: battery.at,
                                z: z_mid,
                            },
                        });
                    }
                }
                BatteryBlockReason::UnknownObstacle {
                    owner_id,
                    kind,
                    reason,
                } => {
                    let blocker_id =
                        super::geometry::normalized_keepout_blocker_id(owner_id, *kind);
                    let interference = LiveInterference {
                        target_id: BATTERY_ITEM_ID.into(),
                        blocker_id,
                        kind: match kind {
                            KeepoutKind::SwitchCutout
                            | KeepoutKind::SwitchHousing
                            | KeepoutKind::SwitchPin => LiveBlockerKind::Switch,
                            KeepoutKind::HotswapSocket => LiveBlockerKind::HotswapSocket,
                            KeepoutKind::ComponentBody | KeepoutKind::ModuleVolume => {
                                LiveBlockerKind::Component
                            }
                            KeepoutKind::Stabilizer => LiveBlockerKind::Stabilizer,
                            KeepoutKind::BatteryAndCable => LiveBlockerKind::Battery,
                            KeepoutKind::PortAccessCorridor => LiveBlockerKind::Port,
                            KeepoutKind::KeycapEnvelope => LiveBlockerKind::KeycapEnvelope,
                            KeepoutKind::ExistingHardware => LiveBlockerKind::Component,
                        },
                        deficit_mm: 1.0,
                        near: false,
                        marker_pose: MarkerPose {
                            at: battery.at,
                            z: z_mid,
                        },
                    };
                    let mut obs =
                        Self::attribute_on(labels, snapshot, board_id, item, interference);
                    obs.qualitative = true;
                    if matches!(reason, UnknownObstacleReason::MissingGeometry) {
                        obs.label = format!("{} (missing height)", obs.label);
                    }
                    if let Some(existing) = obstacles
                        .iter_mut()
                        .find(|o| !o.near && o.blocker_id == obs.blocker_id && o.kind == obs.kind)
                    {
                        *existing = obs;
                    } else {
                        obstacles.push(obs);
                    }
                }
                BatteryBlockReason::ExceedsMaxHeight {
                    limit_mm,
                    required_mm,
                    ..
                } => {
                    let excess = (required_mm - limit_mm).max(0.0);
                    let excess_text = format_mm_for_violation(excess, *required_mm, *limit_mm);
                    let limit_text = format_mm_for_violation(*limit_mm, *required_mm, *limit_mm);
                    obstacles.push(PlacementObstacle {
                        blocker_id: "max-height".into(),
                        kind: PlacementObstacleKind::CaseExterior,
                        label: format!("exceeds {limit_text} mm height limit (+{excess_text} mm)"),
                        deficit_mm: excess,
                        near: false,
                        qualitative: true,
                        marker_pose: MarkerPose {
                            at: battery.at,
                            z: fit.deepest_bottom_z,
                        },
                    });
                }
                BatteryBlockReason::ObstacleIntersection(hit) => {
                    let blocker_id =
                        super::geometry::normalized_keepout_blocker_id(&hit.owner_id, hit.kind);
                    let interference = LiveInterference {
                        target_id: BATTERY_ITEM_ID.into(),
                        blocker_id,
                        kind: match hit.kind {
                            KeepoutKind::SwitchCutout
                            | KeepoutKind::SwitchHousing
                            | KeepoutKind::SwitchPin => LiveBlockerKind::Switch,
                            KeepoutKind::HotswapSocket => LiveBlockerKind::HotswapSocket,
                            KeepoutKind::ComponentBody | KeepoutKind::ModuleVolume => {
                                LiveBlockerKind::Component
                            }
                            KeepoutKind::Stabilizer => LiveBlockerKind::Stabilizer,
                            KeepoutKind::BatteryAndCable => LiveBlockerKind::Battery,
                            KeepoutKind::PortAccessCorridor => LiveBlockerKind::Port,
                            KeepoutKind::KeycapEnvelope => LiveBlockerKind::KeycapEnvelope,
                            KeepoutKind::ExistingHardware => LiveBlockerKind::Component,
                        },
                        deficit_mm: 1.0,
                        near: false,
                        marker_pose: MarkerPose {
                            at: battery.at,
                            z: (hit.z_range.0 + hit.z_range.1) / 2.0,
                        },
                    };
                    let mut obs =
                        Self::attribute_on(labels, snapshot, board_id, item, interference);
                    obs.qualitative = true;
                    if !obstacles
                        .iter()
                        .any(|o| !o.near && o.blocker_id == obs.blocker_id && o.kind == obs.kind)
                    {
                        obstacles.push(obs);
                    }
                }
            }
        }
    }

    fn attribute_on(
        labels: &ObstacleLabels,
        snapshot: &LiveClearanceSnapshot,
        board_id: &str,
        item: &PlacementItem,
        hit: LiveInterference,
    ) -> PlacementObstacle {
        let owner = labels.owner(&hit.blocker_id);
        let named = |fallback: &str| {
            owner
                .and_then(|owner| owner.name.clone())
                .unwrap_or_else(|| fallback.to_owned())
        };
        let is_controller = owner.is_some_and(|owner| owner.controller);
        let kind = live_blocker_obstacle_kind(hit.kind, &hit.blocker_id, is_controller);
        let label = match hit.kind {
            LiveBlockerKind::Switch => {
                Self::switch_attribution(snapshot, board_id, item, &hit.blocker_id).1
            }
            LiveBlockerKind::HotswapSocket => "hotswap socket".into(),
            LiveBlockerKind::Component => {
                if is_controller {
                    "controller".into()
                } else {
                    named("component")
                }
            }
            LiveBlockerKind::Stabilizer => "stabilizer".into(),
            LiveBlockerKind::Battery => "battery".into(),
            LiveBlockerKind::Port => owner
                .and_then(|owner| owner.port.clone())
                .unwrap_or_else(|| "port opening".into()),
            LiveBlockerKind::CaseWall => case_wall_label(&hit.blocker_id).into(),
            LiveBlockerKind::CaseExterior => "case exterior".into(),
            LiveBlockerKind::Pcb => "PCB".into(),
            LiveBlockerKind::StepLip => "alignment step lip".into(),
            LiveBlockerKind::MagneticFit => magnetic_fit_label(&hit.blocker_id).into(),
            LiveBlockerKind::SiblingMount => {
                let magnet = snapshot.mounts.iter().any(|(mount, collection)| {
                    mount.id == hit.blocker_id && is_magnet_mount(snapshot, *collection)
                });
                if magnet {
                    "magnet pocket"
                } else {
                    "screw mount"
                }
                .into()
            }
            LiveBlockerKind::SiblingMagneticRail => "magnetic rail".into(),
            LiveBlockerKind::SiblingGasket => if hit.blocker_id == "gasket-track" {
                "gasket track"
            } else {
                "gasket support"
            }
            .into(),
            LiveBlockerKind::KeycapEnvelope => "keycap".into(),
        };
        let (kind, label) = (
            match hit.kind {
                LiveBlockerKind::Switch => {
                    Self::switch_attribution(snapshot, board_id, item, &hit.blocker_id).0
                }
                _ => kind,
            },
            label,
        );
        PlacementObstacle {
            blocker_id: hit.blocker_id,
            kind,
            label,
            deficit_mm: hit.deficit_mm,
            near: hit.near,
            qualitative: false,
            marker_pose: hit.marker_pose,
        }
    }

    /// A switch hit is a plate cutout when the closest of the owner's switch
    /// keepouts reaching the item is its plate cutout.
    fn switch_attribution(
        snapshot: &LiveClearanceSnapshot,
        board_id: &str,
        item: &PlacementItem,
        owner: &str,
    ) -> (PlacementObstacleKind, String) {
        let switch = (PlacementObstacleKind::Switch, "switch".to_owned());
        let Some(geometry) = Self::geometry_for_snapshot(snapshot, item, board_id) else {
            return switch;
        };
        let (points, circle) = geometry.footprint();
        let band = geometry.z_band();
        let closest = snapshot
            .keepouts
            .iter()
            .filter(|entry| {
                entry.owner == owner
                    && matches!(
                        entry.kind,
                        KeepoutKind::SwitchCutout
                            | KeepoutKind::SwitchHousing
                            | KeepoutKind::SwitchPin
                    )
                    && entry.z_range.0 < band.1
                    && entry.z_range.1 > band.0
            })
            .map(|entry| {
                (
                    signed_gap(points, circle, &entry.points, entry.circle).0,
                    entry.kind,
                )
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        match closest {
            Some((_, KeepoutKind::SwitchCutout)) => {
                (PlacementObstacleKind::PlateCutout, "plate cutout".into())
            }
            _ => switch,
        }
    }

    /// Closure screws must clear the PCB outline (`closures_with_cache`
    /// requires the bore outside the PCB with setback): overlap is red, a
    /// clearance shortfall amber.
    fn pcb_hit_on(
        snapshot: &LiveClearanceSnapshot,
        mount: &Mount,
        bore: &ScrewBoreGeometry,
    ) -> Option<PlacementObstacle> {
        let rings: Vec<&Contour> = snapshot
            .base_rings
            .iter()
            .filter(|ring| !ring.hole && ring.points.len() >= 3)
            .collect();
        let inside = rings
            .iter()
            .any(|ring| polygon_contains(&ring.points, mount.at));
        let edge = rings
            .iter()
            .map(|ring| point_ring_distance(mount.at, &ring.points))
            .fold(f64::INFINITY, f64::min);
        if !edge.is_finite() {
            return None;
        }
        let gap = if inside {
            -(edge + bore.outer_radius)
        } else {
            edge - bore.outer_radius
        };
        let required = snapshot.clearance;
        let (deficit_mm, near) = if gap < 0.0 {
            (required - gap, false)
        } else if gap < required {
            (-gap, true)
        } else {
            return None;
        };
        Some(PlacementObstacle {
            blocker_id: "pcb".into(),
            kind: PlacementObstacleKind::Pcb,
            label: "PCB".into(),
            deficit_mm,
            near,
            qualitative: false,
            marker_pose: MarkerPose {
                at: mount.at,
                z: (bore.z_band.0 + bore.z_band.1) / 2.0,
            },
        })
    }

    /// Mirrors `case::prepare`'s mount-centre checks: a centre inside an
    /// interior hole or outside the exterior is a red `CutoutHole` /
    /// `CaseExterior`, never amber.
    fn kernel_center_checks_on(
        snapshot: &LiveClearanceSnapshot,
        mount: &Mount,
        obstacles: &mut Vec<PlacementObstacle>,
    ) {
        if snapshot
            .holes
            .iter()
            .any(|hole| polygon_contains(hole, mount.at))
        {
            match obstacles
                .iter_mut()
                .find(|obstacle| obstacle.kind == PlacementObstacleKind::CutoutHole)
            {
                Some(obstacle) => obstacle.near = false,
                None => obstacles.push(Self::center_obstacle_on(
                    snapshot,
                    mount,
                    "case-hole",
                    PlacementObstacleKind::CutoutHole,
                    "cutout",
                )),
            }
        }
        let solid: Vec<Contour> = snapshot
            .outer
            .iter()
            .filter(|contour| !contour.hole)
            .cloned()
            .collect();
        if !solid.is_empty() && !inside_outline(mount.at, &solid) {
            match obstacles
                .iter_mut()
                .find(|obstacle| obstacle.kind == PlacementObstacleKind::CaseWall)
            {
                Some(obstacle) => {
                    obstacle.kind = PlacementObstacleKind::CaseExterior;
                    obstacle.label = "case exterior".into();
                    obstacle.near = false;
                }
                None => obstacles.push(Self::center_obstacle_on(
                    snapshot,
                    mount,
                    "case-wall",
                    PlacementObstacleKind::CaseExterior,
                    "case exterior",
                )),
            }
        }
    }

    fn center_obstacle_on(
        snapshot: &LiveClearanceSnapshot,
        mount: &Mount,
        blocker_id: &str,
        kind: PlacementObstacleKind,
        label: &str,
    ) -> PlacementObstacle {
        PlacementObstacle {
            blocker_id: blocker_id.into(),
            kind,
            label: label.into(),
            deficit_mm: mount_radius(mount).unwrap_or(0.0),
            near: false,
            qualitative: false,
            marker_pose: MarkerPose {
                at: mount.at,
                z: (snapshot.stack_range.0 + snapshot.stack_range.1) / 2.0,
            },
        }
    }

    /// Shared battery-access XY overlap check used symmetrically across local
    /// and mirrored partner halves whenever an active mount is evaluated.
    fn mount_battery_access_obstacle(
        snapshot: &LiveClearanceSnapshot,
        mount: &Mount,
        existing_obstacles: &[PlacementObstacle],
        cached_fit: Option<&BatteryFitResult>,
    ) -> Option<PlacementObstacle> {
        let battery = snapshot.battery.as_ref()?;
        if existing_obstacles
            .iter()
            .any(|o| !o.near && o.kind == PlacementObstacleKind::Battery)
        {
            return None;
        }
        let (keepout_points, z_band) = snapshot
            .keepouts
            .iter()
            .find(|entry| entry.kind == KeepoutKind::BatteryAndCable)
            .map(|entry| (entry.points.clone(), entry.z_range))
            .unwrap_or_else(|| {
                let (pts, band, _) = battery_keepout_and_band(snapshot, battery);
                (pts, band)
            });
        if keepout_points.len() >= 3 && mount_hits_battery_access(&keepout_points, mount) {
            let circle = mount_radius(mount).map(|radius| (mount.at, radius));
            let (gap, marker) = signed_gap(&[], circle, &keepout_points, None);
            let z = if z_band.0.is_finite() && z_band.1.is_finite() {
                (z_band.0 + z_band.1) / 2.0
            } else {
                snapshot.pcb_bottom
            };
            return Some(PlacementObstacle {
                blocker_id: BATTERY_ITEM_ID.into(),
                kind: PlacementObstacleKind::Battery,
                label: "battery".into(),
                deficit_mm: (-gap).max(1e-3),
                near: false,
                qualitative: false,
                marker_pose: MarkerPose { at: marker, z },
            });
        }
        if let Some(config) = snapshot.config.as_ref()
            && (battery.recess_in_floor || battery.recess_in_wedge)
        {
            let fit_owned;
            let fit = if let Some(cached) = cached_fit {
                cached
            } else {
                fit_owned = snapshot.solve_battery_fit(battery)?;
                &fit_owned
            };
            let outer_contours = if !snapshot.structural.is_empty() {
                &snapshot.structural
            } else if !snapshot.outer.is_empty() {
                &snapshot.outer
            } else {
                &snapshot.base_rings
            };
            if let Some((pocket_ring, _, pocket_z)) =
                recessed_cnc_pocket_for_fit(config, outer_contours, battery, fit)
                && mount_hits_exact_ring(&pocket_ring, mount)
            {
                let radius = mount_radius(mount).unwrap_or(0.0);
                let (dist, marker) = point_exact_ring_closest(mount.at, &pocket_ring);
                let deficit_mm = if exact_ring_contains(&pocket_ring, mount.at) {
                    (radius + dist).max(1e-3)
                } else {
                    (radius - dist).max(1e-3)
                };
                return Some(PlacementObstacle {
                    blocker_id: BATTERY_ITEM_ID.into(),
                    kind: PlacementObstacleKind::Battery,
                    label: "battery pocket".into(),
                    deficit_mm,
                    near: false,
                    qualitative: false,
                    marker_pose: MarkerPose {
                        at: marker,
                        z: (pocket_z.0 + pocket_z.1) / 2.0,
                    },
                });
            }
        }
        None
    }
}

fn apply_boss_height(mount: &mut Mount, support_height: f64) {
    if !support_height.is_finite() || support_height < 0.0 {
        return;
    }
    if support_height == 0.0 {
        mount.kind = MountKind::Hole;
        mount.boss_diameter = None;
        mount.height = None;
    } else if mount.boss_diameter.is_some() {
        mount.kind = MountKind::Boss;
        mount.height = Some(support_height);
    }
}

fn adjust_unauthored_closure_mount_for_floor(mount: &mut Mount, plate_bottom: f64, floor_z: f64) {
    apply_boss_height(mount, plate_bottom - floor_z);
}

fn adjust_mount_for_floor(
    mount: &mut Mount,
    collection: MountCollection,
    config: &MechanicalConfiguration,
    pcb_bottom: f64,
    floor_z: f64,
) {
    match collection {
        MountCollection::Suspension => {
            let support_height = if config.architecture.is_tray() {
                pcb_bottom - floor_z
            } else {
                config.plate_to_pcb - floor_z
            };
            apply_boss_height(mount, support_height);
        }
        MountCollection::Closure
            if !config.has_authored_closure_mounts()
                && matches!(
                    config.architecture,
                    EnclosureArchitecture::Rigid { .. } | EnclosureArchitecture::Tray { .. }
                ) =>
        {
            adjust_unauthored_closure_mount_for_floor(mount, config.plate_to_pcb, floor_z);
        }
        MountCollection::Closure => {}
    }
}

/// Battery preview geometry: uses `solve_battery_fit` (`physical_z_band`,
/// `pose`, `envelope_polygon`) when the snapshot has configuration context,
/// falling back to `battery_sloped_plane` / flush below PCB for bare snapshots.
fn battery_proxy_geometry(
    snapshot: &LiveClearanceSnapshot,
    battery: &MechanicalBattery,
    board_id: &str,
) -> Option<BatteryProxyGeometry> {
    let fit = snapshot.solve_battery_fit(battery);
    battery_proxy_geometry_with_fit(snapshot, battery, board_id, fit.as_ref())
}

fn battery_proxy_geometry_with_fit(
    snapshot: &LiveClearanceSnapshot,
    battery: &MechanicalBattery,
    board_id: &str,
    fit: Option<&BatteryFitResult>,
) -> Option<BatteryProxyGeometry> {
    if !battery.at.is_finite()
        || !battery.cable_exit.is_finite()
        || !battery.angle_deg.is_finite()
        || ![battery.size.x, battery.size.y, battery.size.z]
            .iter()
            .all(|value| value.is_finite() && *value > 0.0)
    {
        return None;
    }
    let (footprint, z_band, pose) = if let Some(fit) = fit {
        (fit.envelope_polygon.clone(), fit.physical_z_band, fit.pose)
    } else {
        let sloped = (battery.recess_in_wedge && battery.follow_underside)
            .then_some(snapshot.battery_sloped_plane.as_ref())
            .flatten();
        let pose =
            sloped.map(|plane| plane.battery_pose_on_floor(battery, plane.height_at(battery.at)));
        let z_band = match &pose {
            Some(pose) => {
                let half_z = 0.5 * battery.size.x * pose.x_axis.z.abs()
                    + 0.5 * battery.size.y * pose.y_axis.z.abs()
                    + 0.5 * battery.size.z * pose.z_axis.z.abs();
                (pose.origin.z - half_z, pose.origin.z + half_z)
            }
            None => (snapshot.pcb_bottom - battery.size.z, snapshot.pcb_bottom),
        };
        let footprint = effective_battery_envelope(battery, sloped, 0.0);
        (footprint, z_band, pose)
    };
    if footprint.len() < 3 {
        return None;
    }
    Some(BatteryProxyGeometry {
        board_id: board_id.to_owned(),
        battery: battery.clone(),
        footprint,
        z_band: valid_band(z_band)?,
        pose,
    })
}

fn align_mirrored_item_to_snapshot(
    snapshot: &LiveClearanceSnapshot,
    mirrored_item: &mut PlacementItem,
) {
    match mirrored_item {
        PlacementItem::MagneticRail { rail } => {
            if let Some(shell) = &snapshot.magnetic_shell {
                let shift = shell.seam - rail.lower_z_band.1;
                rail.lower_z_band = (rail.lower_z_band.0 + shift, shell.seam);
                rail.upper_z_band = (rail.upper_z_band.0 + shift, rail.upper_z_band.1 + shift);
            }
            if !snapshot.tracks.is_empty()
                && !snapshot
                    .tracks
                    .iter()
                    .any(|track| track.region_id == rail.region_id)
                && let Some(closest) = snapshot.tracks.iter().min_by(|a, b| {
                    let da = crate::geometry2d::point_segment_distance(rail.at, a.start, a.end);
                    let db = crate::geometry2d::point_segment_distance(rail.at, b.start, b.end);
                    da.total_cmp(&db)
                })
            {
                rail.region_id = closest.region_id.clone();
            }
        }
        PlacementItem::Mount { mount, collection } => {
            if let (Some(config), Some(floor_z)) =
                (snapshot.config.as_ref(), snapshot.accepted_floor_z())
            {
                adjust_mount_for_floor(mount, *collection, config, snapshot.pcb_bottom, floor_z);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "placement_draft_tests.rs"]
mod tests;
