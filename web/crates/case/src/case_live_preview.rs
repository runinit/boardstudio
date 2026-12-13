//! Live Case drag preview (Wave H §4.2–4.3): Start-time clearance capture,
//! GPU proxy frame building, and worst-hit guidance/callout formatting.
//!
//! The capture is taken once at gesture Start — an `Rc<LiveClearanceSnapshot>`
//! (host-cached per accepted revision), proxy meshes authored at the accepted
//! pose, and a pose-only fingerprint of the scene. Every Move then evaluates
//! the draft synchronously (`evaluate_drag`) and poses the proxies by id.
//! Every frame (Start and Move alike) carries the full proxy set: the `Rc`
//! mesh buffers make resending cheap and the renderer fingerprint-reuses the
//! GPU upload, so a coalesced Start or a mid-drag scene resubmit can never
//! strand a drag without its proxies. No CAD job, document clone, or debounce
//! sits on the Move path.

use crate::case_gesture_math::mount_radius;
use crate::draft_mesh::{boss_cylinder_proxy, extruded_polygon_mesh, oriented_box_proxy};
use crate::runtime::CadScene;
use boardstudio_application::{Scope, SnapshotToken};
use boardstudio_core_mechanical::mechanical::change::MountCollection as Collection;
use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
    GasketSolidGeometry, MagnetPocketGeometry, MagneticRailGeometry, PlacementCandidate,
    PlacementEvaluation, PlacementGeometry, PlacementObstacle, PlacementObstacleKind,
    ScrewBoreGeometry, TadpolePinGeometry, live_blocker_obstacle_kind,
};
use boardstudio_core_mechanical::mechanical::live_interference::{
    BLOCKER_CLOSURE_SITE, BLOCKER_POCKET_FLOOR, BLOCKER_POCKET_ROOF, BLOCKER_RAIL_DISCS,
    BLOCKER_RAIL_LENGTH, BLOCKER_RAIL_RUN, case_wall_label, magnetic_fit_label,
};
use boardstudio_core_mechanical::mechanical::{
    DragTarget, LiveBlockerKind, LiveClearanceSnapshot, LiveInterference, MAX_LIVE_HITS,
    evaluate_drag,
};
use boardstudio_model::model::{
    BodyRole, CaseBody, ExplosionGroup, MagneticRailProfile, MechanicalGasketSupport, Mount, Pose2,
    Vec2,
};
use boardstudio_web_host::renderer_host::{
    HighlightSeverity, LiveHighlight, LivePreviewBuffers, LiveProxy, SceneMeshEntry,
};
use boardstudio_web_ui_shared::viewport_3d::live_preview::{
    live_translation_matrix, push_live_pose, rigid_2d_delta_matrix,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

/// The dragged geometry a capture is taken for, borrowed from the gesture
/// draft at Start.
pub(crate) enum LiveDragKind<'a> {
    Gasket {
        support_id: &'a str,
        supports: &'a [MechanicalGasketSupport],
    },
    Mount {
        collection: Collection,
        mount: &'a Mount,
        /// Prepared body carrying the mount boss (`"bottom"` / `"plate"`),
        /// already proven present by `mount_constraints` at drag start.
        body_id: &'a str,
    },
}

/// The draft's pending pose set for one Move frame.
pub(crate) enum LivePending<'a> {
    Gasket(&'a [MechanicalGasketSupport]),
    Mount {
        collection: Collection,
        mounts: &'a [Mount],
    },
}

enum ProxyBaseline {
    Gasket {
        support_id: String,
        baseline: MechanicalGasketSupport,
    },
    Mount {
        mount_id: String,
        baseline_at: Vec2,
    },
}

struct ProxySpec {
    id: String,
    mesh: SceneMeshEntry,
    baseline: ProxyBaseline,
}

/// Everything one live Case drag needs, captured once at Start. Lives in the
/// `Drag` preview slot beside the draft and drops with it on End/Cancel.
pub(crate) struct CaseLiveCapture {
    snapshot: Rc<LiveClearanceSnapshot>,
    scope: Scope,
    token: SnapshotToken,
    revision: u64,
    /// Cheap pose-only fingerprint of the accepted assembly the retained
    /// scene was projected from (revision + support/track/stack/body shape).
    /// Compared per Move instead of deep-comparing the whole assembly.
    assembly_revision: u64,
    support_ids: Vec<String>,
    track_count: usize,
    stack_len: usize,
    body_count: usize,
    /// Part id → human reference (`SW12`), resolved once at Start so Move
    /// frames never look parts up for labels or delivered-model tints.
    part_references: BTreeMap<String, String>,
    suspension_ids: Vec<String>,
    closure_ids: Vec<String>,
    contour_count: usize,
    proxies: Vec<ProxySpec>,
    /// Last frame handed to the viewport, for no-op culling.
    pub(crate) last_frame: Option<Rc<LivePreviewBuffers>>,
}

impl CaseLiveCapture {
    pub(crate) fn part_references(&self) -> &BTreeMap<String, String> {
        &self.part_references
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

fn linked_pair<'a>(
    support: &MechanicalGasketSupport,
    supports: &'a [MechanicalGasketSupport],
) -> Option<&'a MechanicalGasketSupport> {
    if support.unlinked {
        return None;
    }
    supports.iter().find(|sibling| {
        sibling.id != support.id
            && !sibling.unlinked
            && (support.pair_id.as_deref() == Some(sibling.id.as_str())
                || sibling.pair_id.as_deref() == Some(support.id.as_str()))
    })
}

/// Boss proxy Z band: the carrying body's base up the mount's boss height
/// (mirrors the base/top derivation in `mount_constraints`).
fn mount_proxy_band(body: &CaseBody, mount: &Mount) -> Option<(f64, f64)> {
    let base = body.z.unwrap_or(0.0);
    let height = mount
        .height
        .filter(|height| height.is_finite() && *height > 0.0)
        .unwrap_or(body.thickness);
    (base.is_finite() && height.is_finite() && height > 0.0).then_some((base, base + height))
}

/// Capture the live context for one gesture. `None` when the scene has no
/// mechanical assembly or any proxy degenerates — the gesture then falls
/// back to handle-only dragging with visible "unavailable" guidance.
pub(crate) fn capture_live(
    snapshot: Rc<LiveClearanceSnapshot>,
    scene: &CadScene,
    suspension: &[Mount],
    closure: &[Mount],
    kind: &LiveDragKind<'_>,
) -> Option<CaseLiveCapture> {
    let assembly = scene.mechanical.as_ref()?;
    let mut proxies = Vec::new();
    match kind {
        LiveDragKind::Gasket {
            support_id,
            supports,
        } => {
            let dragged = supports.iter().find(|support| support.id == *support_id)?;
            let mut posed = vec![dragged];
            if let Some(pair) = linked_pair(dragged, supports) {
                posed.push(pair);
            }
            for support in posed {
                // The compiled pad spans `[pad_inner, pad_inner + width]`
                // along the support normal, so its centre sits half a width
                // beyond the pad's inner edge — not on `support.at`.
                let centre_offset = snapshot.gasket_pad_inner_offset() + support.width * 0.5;
                let centre = Vec2 {
                    x: support.at.x + support.normal.x * centre_offset,
                    y: support.at.y + support.normal.y * centre_offset,
                };
                let baseline = || ProxyBaseline::Gasket {
                    support_id: support.id.clone(),
                    baseline: support.clone(),
                };
                // Pad-above-carrier styles seat a second (upper) pad over
                // the same footprint; it drags rigidly with the lower pad.
                let pads = [
                    (
                        gasket_proxy_id(&support.id),
                        ExplosionGroup::LowerGasket,
                        Some((support.z, support.z + support.thickness)),
                    ),
                    (
                        gasket_upper_proxy_id(&support.id),
                        ExplosionGroup::UpperGasket,
                        snapshot.gasket_pad_upper_z(support),
                    ),
                ];
                let pad_prefix = format!("gasket:{}", support.id);
                for (id, group, band) in pads {
                    let Some(band) = band else { continue };
                    // Reuse the compiled pad's exact stack rank when present.
                    // The group covers styles without one body per support.
                    let layer = assembly.case.bodies.iter().find(|pad| {
                        pad.body.explosion_group == Some(group)
                            && pad
                                .body
                                .id
                                .rsplit_once(':')
                                .is_some_and(|(prefix, _)| prefix == pad_prefix)
                    });
                    let mut mesh = oriented_box_proxy(
                        layer.map_or(id.as_str(), |pad| &pad.body.id),
                        centre,
                        support.tangent,
                        support.length,
                        support.width,
                        band,
                    )?;
                    mesh.explosion_group = Some(group.as_str().into());
                    proxies.push(ProxySpec {
                        id,
                        mesh,
                        baseline: baseline(),
                    });
                }
            }
        }
        LiveDragKind::Mount {
            collection,
            mount,
            body_id,
        } => {
            let id = mount_proxy_id(*collection, &mount.id);
            let body = &scene
                .prepared
                .bodies
                .iter()
                .find(|body| body.body.id == *body_id)?
                .body;
            let radius = mount_radius(mount);
            let hole_radius = mount.hole_diameter / 2.0;
            let hole = (hole_radius > 0.0 && hole_radius < radius).then_some(hole_radius);
            let mut mesh = boss_cylinder_proxy(
                &body.id,
                mount.at,
                radius,
                mount_proxy_band(body, mount)?,
                hole,
            )?;
            mesh.explosion_group = body
                .explosion_group
                .or(match body.role {
                    BodyRole::BottomCase => Some(ExplosionGroup::BottomShell),
                    BodyRole::TopCase => Some(ExplosionGroup::TopShell),
                    BodyRole::Plate => Some(ExplosionGroup::Plate),
                    _ => None,
                })
                .map(|group| group.as_str().into());
            proxies.push(ProxySpec {
                id,
                mesh,
                baseline: ProxyBaseline::Mount {
                    mount_id: mount.id.clone(),
                    baseline_at: mount.at,
                },
            });
        }
    }
    Some(CaseLiveCapture {
        snapshot,
        scope: scene.scope.clone(),
        token: scene.token,
        revision: scene.snapshot.document.revision,
        assembly_revision: assembly.revision,
        support_ids: assembly
            .gasket_supports
            .iter()
            .map(|support| support.id.clone())
            .collect(),
        track_count: assembly.gasket_tracks.len(),
        stack_len: assembly.stack.len(),
        body_count: assembly.case.bodies.len(),
        part_references: scene
            .snapshot
            .document
            .parts
            .iter()
            .filter(|part| !part.reference.trim().is_empty())
            .map(|part| (part.id.clone(), part.reference.clone()))
            .collect(),
        suspension_ids: suspension.iter().map(|mount| mount.id.clone()).collect(),
        closure_ids: closure.iter().map(|mount| mount.id.clone()).collect(),
        contour_count: scene.contours.len(),
        proxies,
        last_frame: None,
    })
}

/// Pose-only gate (§2.5): the retained exact scene may stand in for the drag
/// only while scope/token/revision, the mechanical assembly fingerprint,
/// and the configuration mount sets are unchanged since capture. The draft
/// itself differs from accepted only in the dragged target (+ mirror pair)
/// by construction of the gesture math.
pub(crate) fn is_case_pose_only_compatible(
    capture: &CaseLiveCapture,
    scene: &CadScene,
    suspension: &[Mount],
    closure: &[Mount],
) -> bool {
    scene.is_exact()
        && scene.scope == capture.scope
        && scene.token == capture.token
        && scene.snapshot.document.revision == capture.revision
        && scene.prepared.revision == capture.revision
        && scene.contours.len() == capture.contour_count
        && scene.mechanical.as_ref().is_some_and(|assembly| {
            assembly.revision == capture.assembly_revision
                && assembly.gasket_tracks.len() == capture.track_count
                && assembly.stack.len() == capture.stack_len
                && assembly.case.bodies.len() == capture.body_count
                && capture
                    .support_ids
                    .iter()
                    .eq(assembly.gasket_supports.iter().map(|support| &support.id))
        })
        && capture
            .suspension_ids
            .iter()
            .eq(suspension.iter().map(|mount| &mount.id))
        && capture
            .closure_ids
            .iter()
            .eq(closure.iter().map(|mount| &mount.id))
}

/// Evaluate the draft's pending poses against the captured snapshot. Gasket
/// drags evaluate the dragged support and its mirror pair as one call frame
/// so both halves highlight; results merge worst-first, capped like the
/// evaluator's own output.
pub(crate) fn evaluate_live(
    capture: &CaseLiveCapture,
    pending: &LivePending<'_>,
) -> Vec<LiveInterference> {
    let mut hits = Vec::new();
    // A support with both pads has two proxies but is one drag target.
    let mut evaluated: BTreeSet<&str> = BTreeSet::new();
    match pending {
        LivePending::Gasket(supports) => {
            for proxy in &capture.proxies {
                let ProxyBaseline::Gasket { support_id, .. } = &proxy.baseline else {
                    continue;
                };
                if !evaluated.insert(support_id.as_str()) {
                    continue;
                }
                if let Some(support) = supports.iter().find(|support| &support.id == support_id) {
                    hits.extend(evaluate_drag(
                        &capture.snapshot,
                        &DragTarget::GasketSupport {
                            support: support.clone(),
                        },
                    ));
                }
            }
        }
        LivePending::Mount { collection, mounts } => {
            for proxy in &capture.proxies {
                let ProxyBaseline::Mount { mount_id, .. } = &proxy.baseline else {
                    continue;
                };
                if !evaluated.insert(mount_id.as_str()) {
                    continue;
                }
                if let Some(mount) = mounts.iter().find(|mount| &mount.id == mount_id) {
                    hits.extend(evaluate_drag(
                        &capture.snapshot,
                        &DragTarget::Mount {
                            mount: mount.clone(),
                            collection: *collection,
                        },
                    ));
                }
            }
        }
    }
    hits.sort_by(|a, b| {
        b.deficit_mm
            .total_cmp(&a.deficit_mm)
            .then_with(|| a.blocker_id.cmp(&b.blocker_id))
            .then_with(|| a.target_id.cmp(&b.target_id))
    });
    hits.truncate(MAX_LIVE_HITS);
    hits
}

fn support_pose(support: &MechanicalGasketSupport) -> Pose2 {
    Pose2 {
        at: support.at,
        rotation: support.tangent.y.atan2(support.tangent.x).to_degrees(),
    }
}

/// Every proxy standing in for `target_id` (a gasket support may carry a
/// lower and an upper pad proxy; both tint together).
fn proxy_ids_for_target<'a>(capture: &'a CaseLiveCapture, target_id: &str) -> Vec<&'a str> {
    capture
        .proxies
        .iter()
        .filter_map(|proxy| match &proxy.baseline {
            ProxyBaseline::Gasket { support_id, .. } if support_id == target_id => {
                Some(proxy.id.as_str())
            }
            ProxyBaseline::Mount { mount_id, .. } if mount_id == target_id => {
                Some(proxy.id.as_str())
            }
            _ => None,
        })
        .collect()
}

/// Renderer scene object ids that stand for one blocker, so the tint lands
/// on geometry the user can see: exact gasket pad bodies, keycap bodies,
/// shell bodies for the case wall, and part placeholders / delivered models
/// (addressed by part id and by human reference) for component blockers.
/// Unknown ids are ignored by the renderer, so over-naming is harmless.
fn blocker_scene_ids(capture: &CaseLiveCapture, hit: &LiveInterference) -> Vec<String> {
    let id = hit.blocker_id.trim();
    let mut ids: Vec<String> = match hit.kind {
        LiveBlockerKind::CaseWall => vec!["bottom".to_owned(), "top".to_owned()],
        LiveBlockerKind::SiblingGasket => {
            vec![format!("gasket:{id}:lower"), format!("gasket:{id}:upper")]
        }
        LiveBlockerKind::KeycapEnvelope => vec![format!("keycap:{id}"), id.to_owned()],
        _ => vec![id.to_owned()],
    };
    if let Some(reference) = capture.part_references.get(id)
        && !ids.iter().any(|existing| existing == reference)
    {
        ids.push(reference.clone());
    }
    // A blocker that is itself proxied this gesture (e.g. the mirror pair)
    // tints through its proxies as well as its exact bodies.
    for proxy_id in proxy_ids_for_target(capture, id) {
        if !ids.iter().any(|existing| existing == proxy_id) {
            ids.push(proxy_id.to_owned());
        }
    }
    ids
}

fn severity_of(hit: &LiveInterference) -> HighlightSeverity {
    if hit.deficit_mm > 0.0 {
        HighlightSeverity::Red
    } else {
        HighlightSeverity::Amber
    }
}

/// Build one live frame: the full proxy set (every frame — the renderer
/// fingerprint-reuses unchanged GPU uploads, so a coalesced Start or a
/// mid-drag resubmit can never lose them), rigid poses for the dragged
/// proxies (and no one else), plus the full highlight set for `hits`.
pub(crate) fn build_case_live_frame(
    capture: &CaseLiveCapture,
    pending: &LivePending<'_>,
    hits: &[LiveInterference],
) -> LivePreviewBuffers {
    let mut buffers = LivePreviewBuffers {
        proxies: capture
            .proxies
            .iter()
            .map(|proxy| LiveProxy {
                id: proxy.id.clone(),
                mesh: proxy.mesh.clone(),
            })
            .collect(),
        ..LivePreviewBuffers::default()
    };
    for proxy in &capture.proxies {
        let matrix = match (&proxy.baseline, pending) {
            (
                ProxyBaseline::Gasket {
                    support_id,
                    baseline,
                },
                LivePending::Gasket(supports),
            ) => supports
                .iter()
                .find(|support| &support.id == support_id)
                .map(|next| {
                    rigid_2d_delta_matrix(support_pose(baseline), support_pose(next), None)
                }),
            (
                ProxyBaseline::Mount {
                    mount_id,
                    baseline_at,
                    ..
                },
                LivePending::Mount { mounts, .. },
            ) => mounts
                .iter()
                .find(|mount| &mount.id == mount_id)
                .map(|next| live_translation_matrix(*baseline_at, next.at)),
            _ => None,
        };
        if let Some(matrix) = matrix {
            push_live_pose(&mut buffers, &proxy.id, matrix);
        }
    }
    let mut tints: BTreeMap<String, HighlightSeverity> = BTreeMap::new();
    for hit in hits {
        let severity = severity_of(hit);
        for id in proxy_ids_for_target(capture, &hit.target_id)
            .into_iter()
            .map(str::to_owned)
            .chain(blocker_scene_ids(capture, hit))
        {
            tints
                .entry(id)
                .and_modify(|current| {
                    if severity == HighlightSeverity::Red {
                        *current = HighlightSeverity::Red;
                    }
                })
                .or_insert(severity);
        }
    }
    buffers.highlights = tints
        .into_iter()
        .map(|(id, severity)| LiveHighlight { id, severity })
        .collect();
    buffers
}

/// Human label for one blocker, e.g. `SW12 socket` / `case wall`. Part
/// blockers name their Start-resolved reference (`SW12`) instead of the raw
/// part id; ids that already read as references pass through unchanged.
pub(crate) fn blocker_label(
    references: Option<&BTreeMap<String, String>>,
    hit: &LiveInterference,
) -> String {
    let raw = hit.blocker_id.trim();
    let id = references
        .and_then(|references| references.get(raw))
        .map_or(raw, String::as_str);
    match hit.kind {
        LiveBlockerKind::CaseWall => case_wall_label(raw).to_owned(),
        LiveBlockerKind::Battery => "battery".to_owned(),
        LiveBlockerKind::HotswapSocket => format!("{id} socket"),
        LiveBlockerKind::Switch => format!("{id} switch"),
        LiveBlockerKind::Stabilizer => format!("{id} stabilizer"),
        LiveBlockerKind::Port => format!("{id} port"),
        LiveBlockerKind::SiblingMount => format!("{id} mount"),
        LiveBlockerKind::SiblingGasket => format!("{id} gasket"),
        LiveBlockerKind::SiblingMagneticRail => format!("{id} magnetic rail"),
        LiveBlockerKind::StepLip => "alignment step lip".to_owned(),
        LiveBlockerKind::Pcb => "PCB".to_owned(),
        LiveBlockerKind::CaseExterior => "case exterior".to_owned(),
        LiveBlockerKind::MagneticFit => magnetic_fit_label(raw).to_owned(),
        LiveBlockerKind::KeycapEnvelope => format!("{id} keycap"),
        LiveBlockerKind::Component => id.to_owned(),
    }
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

/// Terse viewport callout for the worst hit: `⚠ -0.8 mm · SW12 socket` (red)
/// or `0.2 mm clear · case wall` (amber). One decimal only — the live deficit
/// is a closest-approach estimate, never labelled exact.
pub(crate) fn callout_text(
    references: Option<&BTreeMap<String, String>>,
    hit: &LiveInterference,
) -> String {
    let label = blocker_label(references, hit);
    if hit.deficit_mm > 0.0 {
        format!("\u{26a0} -{:.1} mm \u{b7} {label}", hit.deficit_mm)
    } else {
        format!("{:.1} mm clear \u{b7} {label}", -hit.deficit_mm)
    }
}

/// Guidance-line text for a valid move with live evaluation available.
pub(crate) fn guidance_text(
    references: Option<&BTreeMap<String, String>>,
    hits: &[LiveInterference],
) -> String {
    match hits.first() {
        None => "Release to place.".to_owned(),
        Some(hit) if hit.deficit_mm > 0.0 => format!(
            "{} \u{2014} release to place anyway, or keep dragging.",
            format_blocked_obstacle(
                live_blocker_obstacle_kind(hit.kind, hit.blocker_id.trim(), false),
                &hit.blocker_id,
                Some(&blocker_label(references, hit)),
                hit.deficit_mm,
            )
        ),
        Some(hit) => format!(
            "Too close to {} ({:.1} mm clear) \u{2014} release to place.",
            blocker_label(references, hit),
            -hit.deficit_mm,
        ),
    }
}

/// The single projected callout the viewport shows for the worst hit.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LiveCallout {
    pub text: String,
    pub at: Vec2,
    pub z: f64,
    pub red: bool,
}

pub(crate) fn worst_callout(
    references: Option<&BTreeMap<String, String>>,
    hits: &[LiveInterference],
) -> Option<LiveCallout> {
    hits.first().map(|hit| LiveCallout {
        text: callout_text(references, hit),
        at: hit.marker_pose.at,
        z: hit.marker_pose.z,
        red: hit.deficit_mm > 0.0,
    })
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

#[derive(Clone)]
enum CachedProxyPose {
    Translation(Vec2),
    Rigid2d(Pose2),
}

#[derive(Clone)]
struct CachedPlacementProxy {
    proxy_id: String,
    shape_key: String,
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

fn screw_bore_shape_key(bore: &ScrewBoreGeometry) -> String {
    format!(
        "bore:{}:{:.4}:{:.4}:{:.4}:{:.4}",
        bore.board_id, bore.bore_radius, bore.outer_radius, bore.z_band.0, bore.z_band.1
    )
}

fn gasket_solid_shape_key(solid: &GasketSolidGeometry, upper: bool) -> String {
    let band = if upper {
        solid.upper_z_band.unwrap_or(solid.z_band)
    } else {
        solid.z_band
    };
    format!(
        "gasket:{}:{}:{:.4}:{:.4}:{:.4}:{:.4}",
        solid.board_id, upper, solid.length, solid.width, band.0, band.1
    )
}

fn build_screw_bore_mesh(proxy_id: &str, bore: &ScrewBoreGeometry) -> Option<SceneMeshEntry> {
    let radius = bore.outer_radius.max(bore.bore_radius);
    let hole =
        (bore.bore_radius > 0.0 && bore.bore_radius < radius - 1e-5).then_some(bore.bore_radius);
    let mut mesh = boss_cylinder_proxy(proxy_id, bore.at, radius, bore.z_band, hole)?;
    mesh.explosion_group = Some(
        match bore.collection {
            Collection::Closure => ExplosionGroup::BottomShell,
            Collection::Suspension => ExplosionGroup::BottomShell,
        }
        .as_str()
        .into(),
    );
    Some(mesh)
}

fn tadpole_shape_key(
    solid: &GasketSolidGeometry,
    part: &str,
    radius: f64,
    band: (f64, f64),
) -> String {
    format!(
        "tadpole:{}:{part}:{radius:.4}:{:.4}:{:.4}",
        solid.board_id, band.0, band.1
    )
}

/// Tadpole pin proxies: lower bulb, stem through the carrier hole, and upper
/// bulb, each a cylinder centred on `pin_at` so drags pose them by translation.
fn build_tadpole_meshes(
    ids: [&str; 3],
    solid: &GasketSolidGeometry,
    pin: &TadpolePinGeometry,
) -> Vec<(String, String, CachedProxyPose, SceneMeshEntry)> {
    let [lower_id, stem_id, upper_id] = ids;
    let parts = [
        (
            lower_id,
            "lower",
            "tadpole",
            pin.bulb_radius,
            Some(solid.z_band),
            ExplosionGroup::LowerGasket,
        ),
        (
            stem_id,
            "stem",
            "tadpole-stem",
            pin.stem_radius,
            pin.stem_z_band,
            pin.stem_explosion_group,
        ),
        (
            upper_id,
            "upper",
            "tadpole-upper",
            pin.bulb_radius,
            solid.upper_z_band,
            ExplosionGroup::UpperGasket,
        ),
    ];
    parts
        .into_iter()
        .filter_map(|(id, part, layer_suffix, radius, band, group)| {
            let band = band?;
            // Carry the compiled stack layer id on `mesh.id` so the host emits
            // `explosionLayer` and exploded view matches the compiled height ranks.
            let layer_id = format!("gasket:{}:{layer_suffix}", solid.support_id);
            let mut mesh = boss_cylinder_proxy(&layer_id, pin.pin_at, radius, band, None)?;
            mesh.explosion_group = Some(group.as_str().into());
            Some((
                id.to_owned(),
                tadpole_shape_key(solid, part, radius, band),
                CachedProxyPose::Translation(pin.pin_at),
                mesh,
            ))
        })
        .collect()
}

fn build_gasket_meshes(
    ids: [&str; 3],
    solid: &GasketSolidGeometry,
) -> Vec<(String, String, CachedProxyPose, SceneMeshEntry)> {
    if let Some(pin) = &solid.tadpole {
        return build_tadpole_meshes(ids, solid, pin);
    }
    let [lower_id, _, upper_id] = ids;
    let mut out = Vec::new();
    let center = solid_pad_center(solid);
    let pose = Pose2 {
        at: center,
        rotation: solid.tangent.y.atan2(solid.tangent.x).to_degrees(),
    };
    if let Some(mut mesh) = oriented_box_proxy(
        lower_id,
        center,
        solid.tangent,
        solid.length,
        solid.width,
        solid.z_band,
    ) {
        mesh.explosion_group = Some(ExplosionGroup::LowerGasket.as_str().into());
        out.push((
            lower_id.to_owned(),
            gasket_solid_shape_key(solid, false),
            CachedProxyPose::Rigid2d(pose),
            mesh,
        ));
    }
    if let Some(upper_band) = solid.upper_z_band
        && let Some(mut mesh) = oriented_box_proxy(
            upper_id,
            center,
            solid.tangent,
            solid.length,
            solid.width,
            upper_band,
        )
    {
        mesh.explosion_group = Some(ExplosionGroup::UpperGasket.as_str().into());
        out.push((
            upper_id.to_owned(),
            gasket_solid_shape_key(solid, true),
            CachedProxyPose::Rigid2d(pose),
            mesh,
        ));
    }
    out
}

fn valid_proxy_band(band: (f64, f64)) -> bool {
    band.0.is_finite() && band.1.is_finite() && band.1 > band.0
}

fn mag_pocket_shape_key(pocket: &MagnetPocketGeometry, side: &str, band: (f64, f64)) -> String {
    format!(
        "mag-pocket:{}:{side}:{:.4}:{:.4}:{:.4}",
        pocket.board_id, pocket.pocket_radius, band.0, band.1
    )
}

fn mag_rail_bar_shape_key(
    rail: &MagneticRailGeometry,
    side: &str,
    handed: i32,
    pts: usize,
    band: (f64, f64),
) -> String {
    format!(
        "mag-rail:{}:bar:{side}:{handed}:{pts}:{:.4}:{:.4}:{:.4}:{:.4}",
        rail.board_id, rail.length, rail.channel_width, band.0, band.1
    )
}

fn mag_rail_disc_land_shape_key(
    rail: &MagneticRailGeometry,
    handed: i32,
    channel_offset: f64,
) -> String {
    format!(
        "mag-rail:{}:disc-land:{handed}:{:.4}:{:.4}:{:.4}:{:.4}:{:.4}",
        rail.board_id,
        rail.length,
        rail.land_width,
        channel_offset,
        rail.land_z_band.0,
        rail.land_z_band.1
    )
}

fn mag_rail_disc_shape_key(
    rail: &MagneticRailGeometry,
    side: &str,
    handed: i32,
    disc_count: usize,
    spacing_mm: f64,
    band: (f64, f64),
) -> String {
    format!(
        "mag-rail:{}:disc:{side}:{handed}:{disc_count}:{spacing_mm:.4}:{:.4}:{:.4}:{:.4}:{:.4}",
        rail.board_id, rail.length, rail.channel_width, band.0, band.1
    )
}

fn build_magnet_pocket_meshes(
    ids: [String; 2],
    pocket: &MagnetPocketGeometry,
) -> Vec<(String, String, CachedProxyPose, SceneMeshEntry)> {
    let [lower_id, upper_id] = ids;
    [
        (
            lower_id,
            "lower",
            pocket.lower_z_band,
            ExplosionGroup::BottomShell,
        ),
        (
            upper_id,
            "upper",
            pocket.upper_z_band,
            ExplosionGroup::TopShell,
        ),
    ]
    .into_iter()
    .filter_map(|(id, side, band, group)| {
        let mut mesh = boss_cylinder_proxy(&id, pocket.at, pocket.pocket_radius, band, None)?;
        mesh.explosion_group = Some(group.as_str().into());
        let shape_key = mag_pocket_shape_key(pocket, side, band);
        Some((id, shape_key, CachedProxyPose::Translation(pocket.at), mesh))
    })
    .collect()
}

fn extruded_proxy_entry(
    id: &str,
    ring: &[Vec2],
    z_band: (f64, f64),
    group: ExplosionGroup,
) -> Option<SceneMeshEntry> {
    if !z_band.0.is_finite() || !z_band.1.is_finite() || z_band.1 <= z_band.0 {
        return None;
    }
    let mesh = extruded_polygon_mesh(ring, z_band.0, z_band.1, None)?;
    if mesh.positions.is_empty() || mesh.positions.len() != mesh.normals.len() {
        return None;
    }
    Some(SceneMeshEntry {
        id: id.to_owned(),
        name: None,
        color: None,
        explosion_group: Some(group.as_str().into()),
        positions: mesh.positions.into(),
        normals: mesh.normals.into(),
        colors: None,
        lines: None,
        edge_starts: None,
        edge_ends: None,
    })
}

fn disc_array_proxy_entry(
    id: &str,
    centers: &[Vec2],
    radius: f64,
    z_band: (f64, f64),
    fallback_ring: &[Vec2],
    group: ExplosionGroup,
) -> Option<SceneMeshEntry> {
    if centers.is_empty() {
        return extruded_proxy_entry(id, fallback_ring, z_band, group);
    }
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    for &center in centers {
        let disc = boss_cylinder_proxy(id, center, radius, z_band, None)?;
        positions.extend_from_slice(&disc.positions);
        normals.extend_from_slice(&disc.normals);
    }
    (!positions.is_empty() && positions.len() == normals.len()).then_some(SceneMeshEntry {
        id: id.to_owned(),
        name: None,
        color: None,
        explosion_group: Some(group.as_str().into()),
        positions: positions.into(),
        normals: normals.into(),
        colors: None,
        lines: None,
        edge_starts: None,
        edge_ends: None,
    })
}

fn build_magnetic_rail_meshes(
    ids: [String; 3],
    rail: &MagneticRailGeometry,
) -> Vec<(String, String, CachedProxyPose, SceneMeshEntry)> {
    let tangent_len = rail.tangent.x.hypot(rail.tangent.y);
    if !tangent_len.is_finite() || tangent_len <= f64::EPSILON {
        return Vec::new();
    }
    let pose = CachedProxyPose::Rigid2d(Pose2 {
        at: rail.channel_center,
        rotation: rail.tangent.y.atan2(rail.tangent.x).to_degrees(),
    });
    let handed = if rail.tangent.x * rail.normal.y - rail.tangent.y * rail.normal.x >= 0.0 {
        1
    } else {
        -1
    };
    let channel_offset = (rail.channel_center.x - rail.at.x) * rail.normal.x
        + (rail.channel_center.y - rail.at.y) * rail.normal.y;
    let [lower_id, upper_id, land_id] = ids;
    let mut out = Vec::new();
    match rail.profile {
        MagneticRailProfile::Bar { .. } => {
            let lower_pts = rail.channel_footprint.len();
            let upper_ring = rail
                .upper_channel_footprint
                .as_deref()
                .unwrap_or(&rail.channel_footprint);
            let upper_pts = upper_ring.len();
            if let Some(mesh) = extruded_proxy_entry(
                &lower_id,
                &rail.channel_footprint,
                rail.lower_z_band,
                ExplosionGroup::BottomShell,
            ) {
                let shape_key =
                    mag_rail_bar_shape_key(rail, "lower", handed, lower_pts, rail.lower_z_band);
                out.push((lower_id, shape_key, pose.clone(), mesh));
            }
            if let Some(mesh) = extruded_proxy_entry(
                &upper_id,
                upper_ring,
                rail.upper_z_band,
                ExplosionGroup::TopShell,
            ) {
                let shape_key =
                    mag_rail_bar_shape_key(rail, "upper", handed, upper_pts, rail.upper_z_band);
                out.push((upper_id, shape_key, pose, mesh));
            }
        }
        MagneticRailProfile::DiscArray { spacing_mm } => {
            let disc_radius = rail.channel_width / 2.0;
            let disc_count = rail.disc_centers.len();
            if let Some(mesh) = extruded_proxy_entry(
                &land_id,
                &rail.land_footprint,
                rail.land_z_band,
                ExplosionGroup::BottomShell,
            ) {
                let shape_key = mag_rail_disc_land_shape_key(rail, handed, channel_offset);
                out.push((land_id, shape_key, pose.clone(), mesh));
            }
            if let Some(mesh) = disc_array_proxy_entry(
                &lower_id,
                &rail.disc_centers,
                disc_radius,
                rail.lower_z_band,
                &rail.channel_footprint,
                ExplosionGroup::BottomShell,
            ) {
                let shape_key = mag_rail_disc_shape_key(
                    rail,
                    "lower",
                    handed,
                    disc_count,
                    spacing_mm,
                    rail.lower_z_band,
                );
                out.push((lower_id, shape_key, pose.clone(), mesh));
            }
            if let Some(mesh) = disc_array_proxy_entry(
                &upper_id,
                &rail.disc_centers,
                disc_radius,
                rail.upper_z_band,
                &rail.channel_footprint,
                ExplosionGroup::TopShell,
            ) {
                let shape_key = mag_rail_disc_shape_key(
                    rail,
                    "upper",
                    handed,
                    disc_count,
                    spacing_mm,
                    rail.upper_z_band,
                );
                out.push((upper_id, shape_key, pose, mesh));
            }
        }
    }
    out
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

/// Returns `(proxy_id, shape_key)` pairs without allocating or extruding any mesh geometry.
fn proxy_descriptors(
    item_id: &str,
    geometry: &PlacementGeometry,
    mirrored: bool,
) -> Vec<(String, String)> {
    match geometry {
        PlacementGeometry::ScrewBore(bore) => {
            let radius = bore.outer_radius.max(bore.bore_radius);
            if !bore.at.is_finite()
                || !radius.is_finite()
                || radius <= 0.0
                || !valid_proxy_band(bore.z_band)
            {
                return Vec::new();
            }
            if bore.bore_radius > 0.0
                && bore.bore_radius < radius - 1e-5
                && !bore.bore_radius.is_finite()
            {
                return Vec::new();
            }
            let proxy_id = if mirrored {
                mirror_mount_proxy_id(bore.collection, item_id)
            } else {
                mount_proxy_id(bore.collection, item_id)
            };
            vec![(proxy_id, screw_bore_shape_key(bore))]
        }
        PlacementGeometry::GasketSolid(solid) => {
            let [lower_id, stem_id, upper_id] = if mirrored {
                [
                    mirror_gasket_proxy_id(item_id),
                    mirror_gasket_stem_proxy_id(item_id),
                    mirror_gasket_upper_proxy_id(item_id),
                ]
            } else {
                [
                    gasket_proxy_id(item_id),
                    gasket_stem_proxy_id(item_id),
                    gasket_upper_proxy_id(item_id),
                ]
            };
            if let Some(pin) = &solid.tadpole {
                if !pin.pin_at.is_finite() {
                    return Vec::new();
                }
                return [
                    (lower_id, "lower", pin.bulb_radius, Some(solid.z_band)),
                    (stem_id, "stem", pin.stem_radius, pin.stem_z_band),
                    (upper_id, "upper", pin.bulb_radius, solid.upper_z_band),
                ]
                .into_iter()
                .filter_map(|(id, part, radius, band)| {
                    let band = band.filter(|&b| valid_proxy_band(b))?;
                    (radius.is_finite() && radius > 0.0)
                        .then(|| (id, tadpole_shape_key(solid, part, radius, band)))
                })
                .collect();
            }
            let center = solid_pad_center(solid);
            if !center.is_finite()
                || !solid.tangent.is_finite()
                || solid.tangent.x.hypot(solid.tangent.y) <= f64::EPSILON
                || !solid.length.is_finite()
                || solid.length <= 0.0
                || !solid.width.is_finite()
                || solid.width <= 0.0
            {
                return Vec::new();
            }
            let mut out = Vec::new();
            if valid_proxy_band(solid.z_band) {
                out.push((lower_id, gasket_solid_shape_key(solid, false)));
            }
            if let Some(upper_band) = solid.upper_z_band
                && valid_proxy_band(upper_band)
            {
                out.push((upper_id, gasket_solid_shape_key(solid, true)));
            }
            out
        }
        PlacementGeometry::MagnetPocket(pocket) => {
            if !pocket.at.is_finite()
                || !pocket.pocket_radius.is_finite()
                || pocket.pocket_radius <= 0.0
            {
                return Vec::new();
            }
            let [lower_id, upper_id] = if mirrored {
                [
                    mirror_mag_pocket_lower_proxy_id(item_id),
                    mirror_mag_pocket_upper_proxy_id(item_id),
                ]
            } else {
                [
                    mag_pocket_lower_proxy_id(item_id),
                    mag_pocket_upper_proxy_id(item_id),
                ]
            };
            [
                (lower_id, "lower", pocket.lower_z_band),
                (upper_id, "upper", pocket.upper_z_band),
            ]
            .into_iter()
            .filter_map(|(id, side, band)| {
                valid_proxy_band(band).then(|| (id, mag_pocket_shape_key(pocket, side, band)))
            })
            .collect()
        }
        PlacementGeometry::MagneticRail(rail) => {
            let tangent_len = rail.tangent.x.hypot(rail.tangent.y);
            if !tangent_len.is_finite() || tangent_len <= f64::EPSILON {
                return Vec::new();
            }
            let handed = if rail.tangent.x * rail.normal.y - rail.tangent.y * rail.normal.x >= 0.0 {
                1
            } else {
                -1
            };
            let channel_offset = (rail.channel_center.x - rail.at.x) * rail.normal.x
                + (rail.channel_center.y - rail.at.y) * rail.normal.y;
            let [lower_id, upper_id, land_id] = if mirrored {
                [
                    mirror_mag_rail_lower_proxy_id(item_id),
                    mirror_mag_rail_upper_proxy_id(item_id),
                    mirror_mag_rail_land_proxy_id(item_id),
                ]
            } else {
                [
                    mag_rail_lower_proxy_id(item_id),
                    mag_rail_upper_proxy_id(item_id),
                    mag_rail_land_proxy_id(item_id),
                ]
            };
            let poly_valid = |ring: &[Vec2], band: (f64, f64)| {
                ring.len() >= 3 && valid_proxy_band(band) && ring.iter().all(|p| p.is_finite())
            };
            let mut out = Vec::new();
            match rail.profile {
                MagneticRailProfile::Bar { .. } => {
                    let lower_pts = rail.channel_footprint.len();
                    let upper_ring = rail
                        .upper_channel_footprint
                        .as_deref()
                        .unwrap_or(&rail.channel_footprint);
                    let upper_pts = upper_ring.len();
                    if poly_valid(&rail.channel_footprint, rail.lower_z_band) {
                        out.push((
                            lower_id,
                            mag_rail_bar_shape_key(
                                rail,
                                "lower",
                                handed,
                                lower_pts,
                                rail.lower_z_band,
                            ),
                        ));
                    }
                    if poly_valid(upper_ring, rail.upper_z_band) {
                        out.push((
                            upper_id,
                            mag_rail_bar_shape_key(
                                rail,
                                "upper",
                                handed,
                                upper_pts,
                                rail.upper_z_band,
                            ),
                        ));
                    }
                }
                MagneticRailProfile::DiscArray { spacing_mm } => {
                    let disc_radius = rail.channel_width / 2.0;
                    let disc_count = rail.disc_centers.len();
                    let discs_valid = |band: (f64, f64)| {
                        if rail.disc_centers.is_empty() {
                            poly_valid(&rail.channel_footprint, band)
                        } else {
                            valid_proxy_band(band)
                                && disc_radius.is_finite()
                                && disc_radius > 0.0
                                && rail.disc_centers.iter().all(|c| c.is_finite())
                        }
                    };
                    if poly_valid(&rail.land_footprint, rail.land_z_band) {
                        out.push((
                            land_id,
                            mag_rail_disc_land_shape_key(rail, handed, channel_offset),
                        ));
                    }
                    if discs_valid(rail.lower_z_band) {
                        out.push((
                            lower_id,
                            mag_rail_disc_shape_key(
                                rail,
                                "lower",
                                handed,
                                disc_count,
                                spacing_mm,
                                rail.lower_z_band,
                            ),
                        ));
                    }
                    if discs_valid(rail.upper_z_band) {
                        out.push((
                            upper_id,
                            mag_rail_disc_shape_key(
                                rail,
                                "upper",
                                handed,
                                disc_count,
                                spacing_mm,
                                rail.upper_z_band,
                            ),
                        ));
                    }
                }
            }
            out
        }
        PlacementGeometry::Battery(_) => Vec::new(),
    }
}

fn describe_geometry(
    item_id: &str,
    geometry: &PlacementGeometry,
    mirrored: bool,
) -> Vec<(String, String, CachedProxyPose, SceneMeshEntry)> {
    match geometry {
        PlacementGeometry::ScrewBore(bore) => {
            let proxy_id = if mirrored {
                mirror_mount_proxy_id(bore.collection, item_id)
            } else {
                mount_proxy_id(bore.collection, item_id)
            };
            build_screw_bore_mesh(&proxy_id, bore)
                .map(|mesh| {
                    vec![(
                        proxy_id,
                        screw_bore_shape_key(bore),
                        CachedProxyPose::Translation(bore.at),
                        mesh,
                    )]
                })
                .unwrap_or_default()
        }
        PlacementGeometry::GasketSolid(solid) => {
            let [lower_id, stem_id, upper_id] = if mirrored {
                [
                    mirror_gasket_proxy_id(item_id),
                    mirror_gasket_stem_proxy_id(item_id),
                    mirror_gasket_upper_proxy_id(item_id),
                ]
            } else {
                [
                    gasket_proxy_id(item_id),
                    gasket_stem_proxy_id(item_id),
                    gasket_upper_proxy_id(item_id),
                ]
            };
            build_gasket_meshes([&lower_id, &stem_id, &upper_id], solid)
        }
        PlacementGeometry::MagnetPocket(pocket) => {
            let ids = if mirrored {
                [
                    mirror_mag_pocket_lower_proxy_id(item_id),
                    mirror_mag_pocket_upper_proxy_id(item_id),
                ]
            } else {
                [
                    mag_pocket_lower_proxy_id(item_id),
                    mag_pocket_upper_proxy_id(item_id),
                ]
            };
            build_magnet_pocket_meshes(ids, pocket)
        }
        PlacementGeometry::MagneticRail(rail) => {
            let ids = if mirrored {
                [
                    mirror_mag_rail_lower_proxy_id(item_id),
                    mirror_mag_rail_upper_proxy_id(item_id),
                    mirror_mag_rail_land_proxy_id(item_id),
                ]
            } else {
                [
                    mag_rail_lower_proxy_id(item_id),
                    mag_rail_upper_proxy_id(item_id),
                    mag_rail_land_proxy_id(item_id),
                ]
            };
            build_magnetic_rail_meshes(ids, rail)
        }
        PlacementGeometry::Battery(_) => Vec::new(),
    }
}

fn current_pose_for(geometry: &PlacementGeometry) -> CachedProxyPose {
    match geometry {
        PlacementGeometry::ScrewBore(bore) => CachedProxyPose::Translation(bore.at),
        PlacementGeometry::GasketSolid(GasketSolidGeometry {
            tadpole: Some(pin), ..
        }) => CachedProxyPose::Translation(pin.pin_at),
        PlacementGeometry::GasketSolid(solid) => CachedProxyPose::Rigid2d(Pose2 {
            at: solid_pad_center(solid),
            rotation: solid.tangent.y.atan2(solid.tangent.x).to_degrees(),
        }),
        PlacementGeometry::MagnetPocket(pocket) => CachedProxyPose::Translation(pocket.at),
        PlacementGeometry::MagneticRail(rail) => CachedProxyPose::Rigid2d(Pose2 {
            at: rail.channel_center,
            rotation: rail.tangent.y.atan2(rail.tangent.x).to_degrees(),
        }),
        PlacementGeometry::Battery(battery) => CachedProxyPose::Translation(battery.battery.at),
    }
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
/// highlights (`HighlightSeverity::Red` / `Amber`) for the active placement draft.
pub(crate) fn build_placement_live_frame(
    cache: &mut PlacementLiveCache,
    _candidates: &[PlacementCandidate],
    evaluations: &[PlacementEvaluation],
    mirror_transform: Option<[f64; 16]>,
    part_references: &BTreeMap<String, String>,
    focus_item_id: Option<&str>,
) -> (LivePreviewBuffers, Option<LiveCallout>) {
    if cache.mirror_transform != mirror_transform {
        cache.clear();
        cache.mirror_transform = mirror_transform;
    }

    struct DesiredGeom<'a> {
        eval_item_id: &'a str,
        is_mirror: bool,
        world_geom: PlacementGeometry,
        descriptors: Vec<(String, String)>,
    }
    let mut desired_geoms: Vec<DesiredGeom<'_>> = Vec::new();
    for eval in evaluations {
        if let Some(geom) = eval.geometry.as_ref() {
            let descriptors = proxy_descriptors(&eval.item_id, geom, false);
            if !descriptors.is_empty() {
                desired_geoms.push(DesiredGeom {
                    eval_item_id: &eval.item_id,
                    is_mirror: false,
                    world_geom: geom.clone(),
                    descriptors,
                });
            }
        }
        if let (Some(mirrored), Some(matrix)) = (eval.mirrored.as_ref(), mirror_transform.as_ref())
        {
            let world_mirrored = transform_geometry_2d(mirrored, matrix);
            let descriptors = proxy_descriptors(&eval.item_id, &world_mirrored, true);
            if !descriptors.is_empty() {
                desired_geoms.push(DesiredGeom {
                    eval_item_id: &eval.item_id,
                    is_mirror: true,
                    world_geom: world_mirrored,
                    descriptors,
                });
            }
        }
    }

    // Check if cache keys/shapes match before building meshes, retaining matching
    // `Rc` mesh buffers so live drags only ship pose matrices.
    let total_desired: usize = desired_geoms.iter().map(|g| g.descriptors.len()).sum();
    let mut next_cached = Vec::with_capacity(total_desired);
    let mut live_poses_to_push: Vec<(String, [f32; 16])> = Vec::new();
    let mut item_proxy_ids: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for desired in desired_geoms {
        let mut built_meshes: Option<Vec<(String, String, CachedProxyPose, SceneMeshEntry)>> = None;
        for (proxy_id, shape_key) in desired.descriptors {
            item_proxy_ids
                .entry(desired.eval_item_id.to_owned())
                .or_default()
                .push(proxy_id.clone());

            if let Some(existing) = cache
                .proxies
                .iter()
                .find(|entry| entry.proxy_id == proxy_id && entry.shape_key == shape_key)
            {
                let pose = current_pose_for(&desired.world_geom);
                let matrix = match (&existing.baseline, &pose) {
                    (CachedProxyPose::Translation(from), CachedProxyPose::Translation(to)) => {
                        ((from.x - to.x).abs() > 1e-6 || (from.y - to.y).abs() > 1e-6)
                            .then(|| live_translation_matrix(*from, *to))
                    }
                    (CachedProxyPose::Rigid2d(from), CachedProxyPose::Rigid2d(to)) => {
                        ((from.at.x - to.at.x).abs() > 1e-6
                            || (from.at.y - to.at.y).abs() > 1e-6
                            || (from.rotation - to.rotation).abs() > 1e-5)
                            .then(|| rigid_2d_delta_matrix(*from, *to, None))
                    }
                    _ => None,
                };
                if let Some(matrix) = matrix {
                    live_poses_to_push.push((proxy_id.clone(), matrix));
                }
                next_cached.push(existing.clone());
            } else {
                let built = built_meshes.get_or_insert_with(|| {
                    #[cfg(test)]
                    {
                        cache.rebuild_calls += 1;
                    }
                    describe_geometry(desired.eval_item_id, &desired.world_geom, desired.is_mirror)
                });
                if let Some((built_id, built_shape, baseline, mesh)) = built
                    .iter()
                    .find(|(built_id, _, _, _)| built_id == &proxy_id)
                    .cloned()
                {
                    next_cached.push(CachedPlacementProxy {
                        proxy_id: built_id,
                        shape_key: built_shape,
                        baseline,
                        mesh,
                    });
                }
            }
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
    for (id, matrix) in live_poses_to_push {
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
    use crate::case_generation_lifecycle::CaseSceneFidelity;
    use boardstudio_application::{AcceptedSnapshot, SessionEpoch};
    use boardstudio_core_mechanical::mechanical::MarkerPose;
    use boardstudio_model::model::{
        MechanicalAssembly, MountKind, PreparedCaseAssemblyIR, ProjectDoc, Readiness, SceneDelta,
    };
    use std::sync::Arc;

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2 { x, y }
    }

    fn support(id: &str, at: Vec2, pair_id: Option<&str>) -> MechanicalGasketSupport {
        MechanicalGasketSupport {
            id: id.into(),
            fit_error: None,
            placement: None,
            region_id: "plate".into(),
            outline_key: "outer".into(),
            anchor: 0.25,
            at,
            tangent: v(1.0, 0.0),
            normal: v(0.0, 1.0),
            length: 8.0,
            width: 3.0,
            z: 2.0,
            thickness: 1.0,
            pair_id: pair_id.map(str::to_owned),
            mirror_axis: pair_id.map(|_| 50.0),
            unlinked: false,
        }
    }

    fn mount(id: &str, at: Vec2) -> Mount {
        Mount {
            id: id.into(),
            kind: MountKind::Boss,
            at,
            hole_diameter: 2.2,
            boss_diameter: Some(5.0),
            height: Some(4.0),
        }
    }

    fn empty_assembly() -> MechanicalAssembly {
        serde_json::from_value(serde_json::json!({
            "revision": 1,
            "case": { "revision": 1, "bodies": [] },
            "stack": [],
            "suggestedMounts": [],
            "nominalPlateContours": [],
            "plateContours": [],
            "diagnostics": []
        }))
        .expect("empty MechanicalAssembly parses")
    }

    fn make_scene(assembly: MechanicalAssembly) -> CadScene {
        let scope = Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 0,
            document_id: "doc".into(),
            board_id: "board".into(),
            instance_id: None,
        };
        let mut document = ProjectDoc::empty("doc", "live preview");
        document.revision = 7;
        let snapshot = AcceptedSnapshot {
            token: SnapshotToken(3),
            session_epoch: SessionEpoch(1),
            document: Arc::new(document),
            scene: Arc::new(SceneDelta {
                module_scenes: vec![],
                revision: 7,
                transaction_id: String::new(),
                changed_ids: vec![],
                transforms: vec![],
                matrix_scenes: vec![],
                contours: vec![],
                board_contours: vec![],
                board_readiness: vec![],
                board_outline_scenes: vec![],
                finding_markers: vec![],
                findings: vec![],
                readiness: Readiness {
                    layout: true,
                    outline: true,
                    pcb: true,
                    case_ready: true,
                },
            }),
        };
        CadScene {
            scope,
            token: SnapshotToken(3),
            snapshot,
            result: Default::default(),
            prepared: Rc::new(PreparedCaseAssemblyIR {
                revision: 7,
                bodies: vec![],
            }),
            physical_fingerprint: None,
            mechanical: Some(Rc::new(assembly)),
            fidelity: CaseSceneFidelity::Exact,
            contours: Rc::from([]),
        }
    }

    fn gasket_capture(supports: Vec<MechanicalGasketSupport>) -> (CadScene, CaseLiveCapture) {
        let mut assembly = empty_assembly();
        assembly.gasket_supports = supports.clone();
        let scene = make_scene(assembly);
        let capture = capture_live(
            Rc::new(LiveClearanceSnapshot::default()),
            &scene,
            &[],
            &[],
            &LiveDragKind::Gasket {
                support_id: "s1",
                supports: &supports,
            },
        )
        .expect("gasket capture");
        (scene, capture)
    }

    fn hit(
        target_id: &str,
        blocker_id: &str,
        kind: LiveBlockerKind,
        deficit_mm: f64,
    ) -> LiveInterference {
        LiveInterference {
            target_id: target_id.into(),
            blocker_id: blocker_id.into(),
            kind,
            deficit_mm,
            near: deficit_mm <= 0.0,
            marker_pose: MarkerPose {
                at: v(12.0, 20.0),
                z: 2.5,
            },
        }
    }

    #[test]
    fn every_frame_carries_dragged_and_pair_proxies_and_poses_only_them() {
        let supports = vec![
            support("s1", v(10.0, 20.0), Some("s2")),
            support("s2", v(90.0, 20.0), Some("s1")),
            support("s3", v(50.0, 55.0), None),
        ];
        let (_scene, capture) = gasket_capture(supports.clone());
        let mut pending = supports.clone();
        pending[0].at = v(14.0, 20.0);
        pending[1].at = v(86.0, 20.0);
        pending[2].at = v(51.0, 55.0);

        let start = build_case_live_frame(&capture, &LivePending::Gasket(&supports), &[]);
        assert_eq!(start.proxies.len(), 2, "dragged + pair upload once");
        assert!(start.highlights.is_empty());

        let moved = build_case_live_frame(&capture, &LivePending::Gasket(&pending), &[]);
        assert_eq!(
            moved
                .proxies
                .iter()
                .map(|proxy| proxy.id.as_str())
                .collect::<Vec<_>>(),
            start
                .proxies
                .iter()
                .map(|proxy| proxy.id.as_str())
                .collect::<Vec<_>>(),
            "Move frames carry the same proxy set as Start (H3)"
        );
        assert_eq!(
            moved.ids,
            [gasket_proxy_id("s1"), gasket_proxy_id("s2")],
            "only dragged + pair are posed, never bystanders"
        );
        assert_eq!(moved.matrices.len(), 32);
        // Column-major translation of the dragged box: +4 mm in X.
        assert!((moved.matrices[12] - 4.0).abs() < 1e-5);
        assert!((moved.matrices[16 + 12] + 4.0).abs() < 1e-5);
    }

    #[test]
    fn hits_map_to_dragged_proxy_and_blocker_highlights_with_red_winning() {
        let supports = vec![support("s1", v(10.0, 20.0), None)];
        let (_scene, capture) = gasket_capture(supports.clone());
        let hits = vec![
            hit("s1", "SW12", LiveBlockerKind::HotswapSocket, 0.8),
            hit("s1", "case-wall", LiveBlockerKind::CaseWall, -0.2),
        ];
        let frame = build_case_live_frame(&capture, &LivePending::Gasket(&supports), &hits);
        let by_id: BTreeMap<_, _> = frame
            .highlights
            .iter()
            .map(|highlight| (highlight.id.as_str(), highlight.severity))
            .collect();
        assert_eq!(
            by_id.get(gasket_proxy_id("s1").as_str()),
            Some(&HighlightSeverity::Red),
            "worst severity wins for the dragged proxy"
        );
        assert_eq!(by_id.get("SW12"), Some(&HighlightSeverity::Red));
        // CaseWall blockers tint the shell bodies, not the raw owner id.
        assert_eq!(by_id.get("bottom"), Some(&HighlightSeverity::Amber));
        assert_eq!(by_id.get("top"), Some(&HighlightSeverity::Amber));
        assert!(!by_id.contains_key("case-wall"));
    }

    #[test]
    fn pose_only_gate_truth_table() {
        let supports = vec![support("s1", v(10.0, 20.0), None)];
        let (scene, capture) = gasket_capture(supports);
        let mounts = [mount("m1", v(5.0, 5.0))];
        // Capture saw no mounts; matching empty sets pass.
        assert!(is_case_pose_only_compatible(&capture, &scene, &[], &[]));
        // A mount appearing mid-gesture breaks the gate.
        assert!(!is_case_pose_only_compatible(
            &capture,
            &scene,
            &mounts,
            &[]
        ));
        assert!(!is_case_pose_only_compatible(
            &capture,
            &scene,
            &[],
            &mounts
        ));

        // Revision change breaks the gate.
        let mut assembly = empty_assembly();
        assembly.gasket_supports = vec![support("s1", v(10.0, 20.0), None)];
        let mut newer = make_scene(assembly);
        Rc::make_mut(&mut newer.prepared).revision = 8;
        assert!(!is_case_pose_only_compatible(&capture, &newer, &[], &[]));

        // Support removed from the assembly breaks the gate.
        let shrunk = make_scene(empty_assembly());
        assert!(!is_case_pose_only_compatible(&capture, &shrunk, &[], &[]));

        // Non-exact (provisional/superseded) scenes break the gate.
        let mut assembly = empty_assembly();
        assembly.gasket_supports = vec![support("s1", v(10.0, 20.0), None)];
        let mut inexact = make_scene(assembly);
        inexact.fidelity = CaseSceneFidelity::Draft;
        assert!(!is_case_pose_only_compatible(&capture, &inexact, &[], &[]));
    }

    #[test]
    fn gasket_proxy_is_centred_on_the_compiled_pad_span() {
        // Default snapshot: pad_inner offset 0, so the pad spans
        // [0, width] along the normal from `at` and its centre sits at
        // at + normal * width/2 = (10, 20 + 1.5).
        let supports = vec![support("s1", v(10.0, 20.0), None)];
        let (_scene, capture) = gasket_capture(supports);
        assert_eq!(capture.proxies.len(), 1, "no upper pad in this style");
        let positions = &capture.proxies[0].mesh.positions;
        let ys: Vec<f32> = positions.iter().skip(1).step_by(3).copied().collect();
        let (min_y, max_y) = (
            ys.iter().copied().fold(f32::INFINITY, f32::min),
            ys.iter().copied().fold(f32::NEG_INFINITY, f32::max),
        );
        assert!(
            (min_y - 20.0).abs() < 1e-5 && (max_y - 23.0).abs() < 1e-5,
            "pad proxy must span [pad_inner, pad_inner + width] along the normal: {min_y}..{max_y}"
        );
    }

    #[test]
    fn gasket_proxies_carry_the_compiled_pad_layers() {
        use boardstudio_core_mechanical::mechanical::{
            MechanicalTarget, build_live_snapshot, effective_inputs,
        };
        use boardstudio_model::model::CaseIR;
        use boardstudio_web_runtime::test_support::TestDoc;

        let mut assembly = empty_assembly();
        let supports = vec![support("s1", v(10.0, 20.0), None)];
        assembly.gasket_supports = supports.clone();
        let pads = [
            ("gasket:s1:lower", ExplosionGroup::LowerGasket, 2.0),
            ("gasket:s1:upper", ExplosionGroup::UpperGasket, 5.0),
        ];
        assembly.case.bodies = pads
            .iter()
            .map(|&(id, group, z)| CaseIR {
                revision: 7,
                body: CaseBody {
                    id: id.into(),
                    explosion_group: Some(group),
                    z: Some(z),
                    thickness: 1.0,
                    ..Default::default()
                },
                contours: Vec::new(),
            })
            .collect();
        // The compiled upper pad band now arrives via LivePlacementContext
        // (Track 3 Wave 3A) instead of BodyOp scraping.
        assembly.live_placement = Some(boardstudio_model::model::LivePlacementContext {
            effective_board_contours: Vec::new(),
            outer_shell_contours: Vec::new(),
            keepouts: Vec::new(),
            datums: boardstudio_model::model::LiveStackDatums {
                pcb_bottom: 0.0,
                plate_bottom: 0.0,
                suspension_top: 0.0,
                stack_range: (0.0, 0.0),
                battery_z_band: None,
                tray_driver_radius: None,
                clearance: 0.0,
                minimum_wall: 0.0,
                settings_tolerance: 0.0,
                travel_down: 0.0,
                travel_up: 0.0,
                travel_tolerance: 0.0,
            },
            closure_spec: None,
            gasket: Some(boardstudio_model::model::LiveGasketContext {
                style: boardstudio_model::model::GasketStyle::PoronStrip,
                pad_inner: 0.0,
                upper_z_band: Some((5.0, 6.0)),
                tadpole_stem: None,
                tower: None,
            }),
            magnetic_shell: None,
            battery_underside_plane: None,
        });
        let scene = make_scene(assembly);
        let document = TestDoc::new("gasket-proxy").board("board", &[]).build();
        let inputs = effective_inputs(
            &document,
            &[],
            &MechanicalTarget::Board {
                board_id: "board".into(),
            },
        )
        .unwrap();
        let snapshot = build_live_snapshot(&document, &inputs, scene.mechanical.as_ref().unwrap());
        let capture = capture_live(
            Rc::new(snapshot),
            &scene,
            &[],
            &[],
            &LiveDragKind::Gasket {
                support_id: "s1",
                supports: &supports,
            },
        )
        .unwrap();
        let frame = build_case_live_frame(&capture, &LivePending::Gasket(&supports), &[]);
        assert_eq!(
            frame.ids,
            [gasket_proxy_id("s1"), gasket_upper_proxy_id("s1")]
        );
        assert_eq!(frame.proxies.len(), pads.len());
        for (proxy, (id, group, _)) in frame.proxies.iter().zip(pads) {
            assert_eq!(proxy.mesh.id, id);
            assert_eq!(proxy.mesh.explosion_group.as_deref(), Some(group.as_str()));
        }
    }

    #[test]
    fn mount_proxy_carries_the_carrier_layer_and_explosion_group() {
        use boardstudio_model::model::PreparedCaseIR;

        for (body_id, role, group, expected) in [
            ("bottom", BodyRole::BottomCase, None, "bottom-shell"),
            ("top-case", BodyRole::TopCase, None, "top-shell"),
            (
                "layer:bezel",
                BodyRole::TopCase,
                Some(ExplosionGroup::TopShell),
                "top-shell",
            ),
        ] {
            let mut scene = make_scene(empty_assembly());
            Rc::make_mut(&mut scene.prepared)
                .bodies
                .push(PreparedCaseIR {
                    revision: 7,
                    body: CaseBody {
                        id: body_id.into(),
                        role,
                        explosion_group: group,
                        z: Some(1.0),
                        thickness: 2.0,
                        ..Default::default()
                    },
                    regions: Vec::new(),
                });
            let mount = mount("m1", v(10.0, 20.0));
            let capture = capture_live(
                Rc::new(LiveClearanceSnapshot::default()),
                &scene,
                &[],
                std::slice::from_ref(&mount),
                &LiveDragKind::Mount {
                    collection: Collection::Closure,
                    mount: &mount,
                    body_id,
                },
            )
            .unwrap();
            let [proxy] = capture.proxies.as_slice() else {
                panic!("one mount proxy expected")
            };
            assert_eq!(proxy.id, mount_proxy_id(Collection::Closure, "m1"));
            assert_eq!(proxy.mesh.id, body_id);
            assert_eq!(proxy.mesh.explosion_group.as_deref(), Some(expected));
        }
    }

    #[test]
    fn blocker_scene_ids_map_to_visible_scene_objects() {
        let supports = vec![support("s1", v(10.0, 20.0), None)];
        let (_scene, mut capture) = gasket_capture(supports);
        capture
            .part_references
            .insert("part-1".to_owned(), "SW1".to_owned());
        assert_eq!(
            blocker_scene_ids(
                &capture,
                &hit("s1", "g2", LiveBlockerKind::SiblingGasket, 1.0)
            ),
            ["gasket:g2:lower", "gasket:g2:upper"]
        );
        assert_eq!(
            blocker_scene_ids(
                &capture,
                &hit("s1", "part-1", LiveBlockerKind::KeycapEnvelope, 1.0)
            ),
            ["keycap:part-1", "part-1", "SW1"]
        );
        assert_eq!(
            blocker_scene_ids(
                &capture,
                &hit("s1", "part-1", LiveBlockerKind::Component, 1.0)
            ),
            ["part-1", "SW1"],
            "delivered models are addressed by reference as well as part id"
        );
        assert_eq!(
            blocker_scene_ids(
                &capture,
                &hit("s1", "case-wall", LiveBlockerKind::CaseWall, 1.0)
            ),
            ["bottom", "top"]
        );
    }

    #[test]
    fn placement_live_frame_builds_primary_and_mirrored_proxies_reuses_buffers_and_tints() {
        use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
            PlacementItem, ScrewThread,
        };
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
        let candidates = vec![
            PlacementCandidate {
                item: PlacementItem::Mount {
                    mount: mount("m1", v(20.0, 20.0)),
                    collection: Collection::Suspension,
                },
                pinned: true,
            },
            PlacementCandidate {
                item: PlacementItem::GasketSupport {
                    support: support("g1", v(10.0, 30.0), None),
                },
                pinned: false,
            },
        ];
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

        let (frame1, callout1) = build_placement_live_frame(
            &mut cache,
            &candidates,
            &evals,
            Some(mirror),
            &refs,
            Some("m1"),
        );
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
        let (frame2, _) = build_placement_live_frame(
            &mut cache,
            &candidates,
            &evals_moved,
            Some(mirror),
            &refs,
            Some("m1"),
        );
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
            &[],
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
                .map(|p| p.shape_key.as_str())
                .collect::<std::collections::BTreeSet<_>>()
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
            &[],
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
            &[],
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
            &[],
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
            &[],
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
            &[],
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
            &[],
            &rail_moved_again,
            Some(mirror),
            &refs,
            Some("rail-bar"),
        );
        assert_eq!(
            cache.rebuild_calls, 0,
            "cache hit drag frame must not call describe_geometry"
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
            &[],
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
            &[],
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

    #[test]
    fn blocker_label_distinguishes_magnetic_fit_kinds() {
        for (blocker_id, expected) in [
            ("rail-length", "minimum magnetic rail length"),
            ("rail-run", "straight perimeter run"),
            ("pocket-floor", "blind pocket floor"),
            ("pocket-roof", "blind pocket roof"),
            (BLOCKER_RAIL_DISCS, magnetic_fit_label(BLOCKER_RAIL_DISCS)),
            ("magnetic-fit", "magnetic closure fit"),
        ] {
            let hit = LiveInterference {
                target_id: "r1".into(),
                blocker_id: blocker_id.into(),
                kind: LiveBlockerKind::MagneticFit,
                deficit_mm: 1.0,
                near: false,
                marker_pose: MarkerPose {
                    at: Vec2::default(),
                    z: 0.0,
                },
            };
            assert_eq!(blocker_label(None, &hit), expected, "{blocker_id}");
        }
    }
}
