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
use crate::draft_mesh::{boss_cylinder_proxy, oriented_box_proxy};
use crate::mechanical_settings::MechanicalMountCollection as Collection;
use crate::runtime::CadScene;
use boardstudio_application::{Scope, SnapshotToken};
use boardstudio_core_mechanical::mechanical::{
    DragTarget, LiveBlockerKind, LiveClearanceSnapshot, LiveInterference, MAX_LIVE_HITS,
    evaluate_drag,
};
use boardstudio_model::model::{
    BodyRole, CaseBody, ExplosionGroup, MechanicalGasketSupport, Mount, Pose2, Vec2,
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
                .or_else(|| match body.effective_role() {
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
        LiveBlockerKind::KeycapEnvelope => vec![
            format!("keycap:{id}"),
            format!("keycap-legend:{id}"),
            id.to_owned(),
        ],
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
        LiveBlockerKind::CaseWall => "case wall".to_owned(),
        LiveBlockerKind::Battery => "battery".to_owned(),
        LiveBlockerKind::HotswapSocket => format!("{id} socket"),
        LiveBlockerKind::Switch => format!("{id} switch"),
        LiveBlockerKind::Stabilizer => format!("{id} stabilizer"),
        LiveBlockerKind::Port => format!("{id} port"),
        LiveBlockerKind::SiblingMount => format!("{id} mount"),
        LiveBlockerKind::SiblingGasket => format!("{id} gasket"),
        LiveBlockerKind::KeycapEnvelope => format!("{id} keycap"),
        LiveBlockerKind::Component => id.to_owned(),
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
            "Overlaps {} by {:.1} mm \u{2014} release to place anyway, or keep dragging.",
            blocker_label(references, hit),
            hit.deficit_mm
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
    fn guidance_and_callout_cover_clear_amber_and_red() {
        assert_eq!(guidance_text(None, &[]), "Release to place.");
        assert_eq!(worst_callout(None, &[]), None);

        let amber = hit("s1", "case-wall", LiveBlockerKind::CaseWall, -0.24);
        assert_eq!(callout_text(None, &amber), "0.2 mm clear \u{b7} case wall");
        assert_eq!(
            guidance_text(None, std::slice::from_ref(&amber)),
            "Too close to case wall (0.2 mm clear) \u{2014} release to place."
        );
        let callout = worst_callout(None, std::slice::from_ref(&amber)).expect("amber callout");
        assert!(!callout.red && callout.at == v(12.0, 20.0) && (callout.z - 2.5).abs() < 1e-9);

        let red = hit("s1", "SW12", LiveBlockerKind::HotswapSocket, 0.84);
        assert_eq!(
            callout_text(None, &red),
            "\u{26a0} -0.8 mm \u{b7} SW12 socket"
        );
        assert_eq!(
            guidance_text(None, std::slice::from_ref(&red)),
            "Overlaps SW12 socket by 0.8 mm \u{2014} release to place anyway, or keep dragging."
        );
        assert!(
            worst_callout(None, std::slice::from_ref(&red))
                .expect("red")
                .red
        );
        assert_eq!(
            blocker_label(None, &hit("m1", "U1", LiveBlockerKind::Component, 1.0)),
            "U1"
        );
        // Start-resolved references replace raw part ids in labels (M2).
        let references: BTreeMap<String, String> =
            [("part-uuid-12".to_owned(), "SW12".to_owned())].into();
        let by_id = hit("s1", "part-uuid-12", LiveBlockerKind::HotswapSocket, 0.5);
        assert_eq!(blocker_label(Some(&references), &by_id), "SW12 socket");
        assert_eq!(
            callout_text(Some(&references), &by_id),
            "\u{26a0} -0.5 mm \u{b7} SW12 socket"
        );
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
                        role: Some(role),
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
            ["keycap:part-1", "keycap-legend:part-1", "part-1", "SW1"]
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
    fn proxy_ids_follow_the_live_proxy_scheme() {
        assert_eq!(gasket_proxy_id("s1"), "live-proxy:gasket:s1");
        assert_eq!(gasket_upper_proxy_id("s1"), "live-proxy:gasket:s1:upper");
        assert_eq!(
            mount_proxy_id(Collection::Suspension, "m1"),
            "live-proxy:mount:suspension/m1"
        );
        assert_eq!(
            mount_proxy_id(Collection::Closure, "m1"),
            "live-proxy:mount:closure/m1"
        );
    }

    #[test]
    fn evaluate_live_against_empty_snapshot_is_clear() {
        let supports = vec![support("s1", v(10.0, 20.0), None)];
        let (_scene, capture) = gasket_capture(supports.clone());
        assert!(evaluate_live(&capture, &LivePending::Gasket(&supports)).is_empty());
    }
}
