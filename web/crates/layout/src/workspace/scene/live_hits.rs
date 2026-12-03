use super::inputs::LayoutCanvasInputs;
use crate::screen_scale::px_to_world;
use boardstudio_application::Scope;
use boardstudio_model::model::{Part, ProjectDoc, SceneDelta, Vec2};
use boardstudio_web_ui_shared::svg_points::polygon_points;
use dioxus::prelude::*;

/// One Layout live-interference outline: the dragged part's world footprint
/// plus its worst hit's deficit (Wave H §4.3).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LayoutLiveHit {
    pub part_id: String,
    pub points: Vec<Vec2>,
    pub deficit_mm: f64,
    pub near: bool,
}

/// Mechanical configuration for `scope` (instance-local first, then shared).
/// `None` disables the Layout live bridge for this board.
pub(super) fn mechanical_configuration<'a>(
    document: &'a ProjectDoc,
    scope: &Scope,
) -> Option<&'a boardstudio_model::model::MechanicalConfiguration> {
    let instance = scope.instance_id.as_deref().and_then(|instance_id| {
        document
            .hardware
            .as_ref()?
            .instances
            .iter()
            .find(|instance| instance.id == instance_id)
            .and_then(|instance| instance.mechanical.as_ref())
    });
    instance.or(document.mechanical.as_ref())
}

/// Whether the active scope is a flipped physical half. The clearance
/// snapshot for such a scope is built from the mirrored document, so live
/// targets must be mirrored into its frame before evaluation.
fn scope_is_flipped(document: &ProjectDoc, scope: &Scope) -> bool {
    scope.instance_id.as_deref().is_some_and(|instance_id| {
        document
            .hardware
            .as_ref()
            .and_then(|hardware| {
                hardware
                    .instances
                    .iter()
                    .find(|instance| instance.id == instance_id)
            })
            .is_some_and(|instance| instance.flipped)
    })
}

/// The part profile the compiler resolves for `definition` (configuration
/// override first, then the definition's own profile).
fn part_profile<'a>(
    configuration: &'a boardstudio_model::model::MechanicalConfiguration,
    definition: &'a boardstudio_model::model::PartDefinition,
) -> Option<&'a boardstudio_model::model::MechanicalPartProfile> {
    configuration
        .profiles
        .iter()
        .find(|profile| profile.definition_id == definition.id)
        .or(definition.mechanical_profile.as_ref())
}

/// Mounted-face Z band for a dragged component target, mirroring the
/// compiler's keepout derivation (`keepouts::component_band` + the
/// courtyard-only volume in `keepouts::add_part`): the mounted face flips
/// for `reverse_mount` parts, authored clearance volumes give the real
/// part height, and the fallback reserves only the PCB-to-plate cavity on
/// top (or the unspecified under-PCB depth below) — never the keycap
/// envelope band, so normally spaced neighbours do not false-red. Datums
/// put the PCB top at 0 and its bottom at `-pcb_thickness`; commit remains
/// the exact authority (§3.5).
pub(super) fn component_z_band(
    part: &Part,
    definition: &boardstudio_model::model::PartDefinition,
    configuration: &boardstudio_model::model::MechanicalConfiguration,
    side: boardstudio_model::model::Side,
) -> (f64, f64) {
    // Mirrors `keepouts::UNSPECIFIED_UNDER_PCB_DEPTH`.
    const UNSPECIFIED_UNDER_PCB_DEPTH: f64 = 2.5;
    let pcb_thickness = configuration.pcb_thickness;
    let on_bottom = (side == boardstudio_model::model::Side::Back)
        ^ part.generator_flag(definition, "reverse_mount", false);
    let authored_height = part_profile(configuration, definition)
        .and_then(|profile| profile.clearance_volumes.as_ref())
        .and_then(|volumes| {
            volumes
                .iter()
                .filter(|volume| {
                    volume.z.is_finite() && volume.height.is_finite() && volume.height > 0.0
                })
                .map(|volume| volume.z + volume.height)
                .fold(None::<f64>, |best, top| {
                    Some(best.map_or(top, |best| best.max(top)))
                })
        })
        .filter(|height| height.is_finite() && *height > 0.0);
    if on_bottom {
        (
            -pcb_thickness - authored_height.unwrap_or(UNSPECIFIED_UNDER_PCB_DEPTH),
            -pcb_thickness,
        )
    } else {
        let cavity = configuration.plate_to_pcb;
        (
            0.0,
            authored_height.unwrap_or(if cavity.is_finite() && cavity > 0.0 {
                cavity
            } else {
                UNSPECIFIED_UNDER_PCB_DEPTH
            }),
        )
    }
}

/// One part moved by the running drag preview: its canvas-frame courtyard
/// for the overlay plus the snapshot-frame drag targets to evaluate.
pub(super) struct MovedPart {
    pub(super) part_id: String,
    pub(super) points: Vec<Vec2>,
    pub(super) targets: Vec<boardstudio_core_mechanical::mechanical::DragTarget>,
}

fn pose_changed(
    before: &boardstudio_model::model::Pose2,
    next: &boardstudio_model::model::Pose2,
) -> bool {
    (before.at.x - next.at.x).abs() > 1e-9
        || (before.at.y - next.at.y).abs() > 1e-9
        || (before.rotation - next.rotation).abs() > 1e-9
}

/// Accepted pose for a part: the accepted scene transform when the scene
/// carries one (the evaluated seat), else the authored document pose.
fn accepted_pose<'a>(
    part: &'a Part,
    accepted_scene: &'a SceneDelta,
) -> &'a boardstudio_model::model::Pose2 {
    accepted_scene
        .transforms
        .iter()
        .find(|transform| transform.id == part.id)
        .map_or(&part.pose, |transform| &transform.pose)
}

/// Part ids whose pose differs between the accepted scene and the drag
/// preview scene. Preview poses live in `SceneDelta.transforms` — the
/// preview's document is the accepted document, so document poses never
/// move during a drag.
pub(super) fn moved_part_ids(
    accepted: &ProjectDoc,
    accepted_scene: &SceneDelta,
    preview_scene: &SceneDelta,
) -> Vec<String> {
    preview_scene
        .transforms
        .iter()
        .filter_map(|transform| {
            let part = accepted.parts.iter().find(|part| part.id == transform.id)?;
            pose_changed(accepted_pose(part, accepted_scene), &transform.pose)
                .then(|| part.id.clone())
        })
        .collect()
}

/// Mirror a canvas-frame footprint into a flipped half's snapshot frame
/// (x negated, winding reversed), matching the document mirroring the
/// snapshot itself was built from.
pub(super) fn mirrored_footprint(points: &[Vec2]) -> Vec<Vec2> {
    points
        .iter()
        .rev()
        .map(|point| Vec2 {
            x: -point.x,
            y: point.y,
        })
        .collect()
}

/// Moved parts with their evaluation targets. Parts carrying authored port
/// openings lower to `DragTarget::Port`; a part seated exactly on the
/// configured battery lowers to `DragTarget::Battery` (carrying the cable
/// exit along by the drag delta); everything else is a component target
/// over its effective courtyard and real mounted-face Z band.
pub(super) fn moved_parts(
    accepted: &ProjectDoc,
    accepted_scene: &SceneDelta,
    preview_scene: &SceneDelta,
    configuration: &boardstudio_model::model::MechanicalConfiguration,
    flipped: bool,
) -> Vec<MovedPart> {
    use boardstudio_core_mechanical::mechanical::DragTarget;
    use boardstudio_model::model::Side;
    preview_scene
        .transforms
        .iter()
        .filter_map(|transform| {
            let part = accepted.parts.iter().find(|part| part.id == transform.id)?;
            let before = accepted_pose(part, accepted_scene);
            if !pose_changed(before, &transform.pose) {
                return None;
            }
            let definition = accepted
                .definitions
                .iter()
                .find(|definition| definition.id == part.definition_id)?;
            let courtyard = definition.effective_courtyard(part.keycap);
            if courtyard.points.len() < 3 {
                return None;
            }
            let to_world = |points: &[Vec2]| -> Vec<Vec2> {
                points
                    .iter()
                    .map(|point| {
                        boardstudio_core_kernel::geometry::part_to_world(
                            *point,
                            &transform.pose,
                            part.side.clone(),
                        )
                    })
                    .collect()
            };
            let points = to_world(&courtyard.points);
            let eval_points = if flipped {
                mirrored_footprint(&points)
            } else {
                points.clone()
            };
            // Mirroring swaps the mounted face in the snapshot frame.
            let eval_side = if flipped {
                match part.side {
                    Side::Front => Side::Back,
                    Side::Back => Side::Front,
                }
            } else {
                part.side.clone()
            };
            let mirror_point = |point: Vec2| {
                if flipped {
                    Vec2 {
                        x: -point.x,
                        y: point.y,
                    }
                } else {
                    point
                }
            };
            let profile = part_profile(configuration, definition);
            let targets = if let Some(battery) = &configuration.battery
                && (before.at.x - battery.at.x).abs() <= 1e-6
                && (before.at.y - battery.at.y).abs() <= 1e-6
            {
                let mut moved_battery = battery.clone();
                moved_battery.at = mirror_point(transform.pose.at);
                moved_battery.cable_exit = mirror_point(Vec2 {
                    x: battery.cable_exit.x + (transform.pose.at.x - before.at.x),
                    y: battery.cable_exit.y + (transform.pose.at.y - before.at.y),
                });
                vec![DragTarget::Battery {
                    battery: moved_battery,
                }]
            } else if !definition.port_interfaces.is_empty()
                && let Some(openings) = profile.and_then(|profile| profile.openings.as_ref())
                && openings.iter().any(|opening| opening.points.len() >= 3)
            {
                openings
                    .iter()
                    .filter(|opening| opening.points.len() >= 3)
                    .enumerate()
                    .map(|(index, opening)| {
                        let mut points = to_world(&opening.points);
                        if flipped {
                            points = mirrored_footprint(&points);
                        }
                        DragTarget::Port {
                            opening_id: format!("{}:port:{index}", part.id),
                            points,
                            z: (opening.z, opening.z + opening.height),
                        }
                    })
                    .collect()
            } else {
                vec![DragTarget::Component {
                    part_id: part.id.clone(),
                    footprint: eval_points,
                    z: component_z_band(part, definition, configuration, eval_side),
                }]
            };
            Some(MovedPart {
                part_id: part.id.clone(),
                points,
                targets,
            })
        })
        .collect()
}

/// Pure evaluation half of the Layout live bridge: moved parts against the
/// cached clearance snapshot, worst hit per part. Every co-dragged part id
/// rides along as ignored, so group-dragged parts never collide with each
/// other's (or their own lowered targets') pre-drag positions.
pub(crate) fn layout_live_hits(
    snapshot: &boardstudio_core_mechanical::mechanical::LiveClearanceSnapshot,
    accepted: &ProjectDoc,
    accepted_scene: &SceneDelta,
    preview_scene: &SceneDelta,
    configuration: &boardstudio_model::model::MechanicalConfiguration,
    flipped: bool,
) -> Vec<LayoutLiveHit> {
    let moved = moved_parts(
        accepted,
        accepted_scene,
        preview_scene,
        configuration,
        flipped,
    );
    let co_dragged: Vec<String> = moved.iter().map(|part| part.part_id.clone()).collect();
    moved
        .into_iter()
        .filter_map(|part| {
            let worst = part
                .targets
                .iter()
                .flat_map(|target| snapshot.evaluate_drag_ignoring(target, &co_dragged))
                .max_by(|a, b| a.deficit_mm.total_cmp(&b.deficit_mm))?;
            Some(LayoutLiveHit {
                part_id: part.part_id,
                points: part.points,
                deficit_mm: worst.deficit_mm,
                near: worst.near,
            })
        })
        .collect()
}

/// Wave H Layout bridge (§4.3/§4.4): while a part drag preview runs on a
/// board with a mechanical configuration, outline live interference hits in
/// the 2D SVG — red for overlap, amber for clearance shortfall — with a
/// terse deficit label. The snapshot comes from the per-revision host cache
/// (built once, then hits), so Move frames never resolve; with no snapshot
/// the drag simply shows no Case feedback. No drag math changes here.
pub(super) fn layout_live_hit_overlay(input: &LayoutCanvasInputs<'_>, width: f64) -> Element {
    if input.model.display_preview.is_none() {
        return rsx! {};
    }
    let Some(configuration) = mechanical_configuration(&input.snapshot.document, input.scope)
    else {
        return rsx! {};
    };
    // Drag-preview poses live in the preview scene's transforms; the canvas
    // source document IS the accepted document and never moves mid-drag.
    let preview_scene = &input.camera.canvas_source.scene;
    if moved_part_ids(
        &input.snapshot.document,
        &input.snapshot.scene,
        preview_scene,
    )
    .is_empty()
    {
        return rsx! {};
    }
    let runtime = input.store.runtime();
    let Some(snapshot) = runtime.live_clearance_snapshot(input.scope) else {
        return rsx! {};
    };
    let hits = layout_live_hits(
        &snapshot,
        &input.snapshot.document,
        &input.snapshot.scene,
        preview_scene,
        configuration,
        scope_is_flipped(&input.snapshot.document, input.scope),
    );
    if hits.is_empty() {
        return rsx! {};
    }
    let label_font = px_to_world(11.0, width, (input.zoom_surface_size)().0);
    let label_offset = px_to_world(12.0, width, (input.zoom_surface_size)().0);
    rsx! {
        for hit in hits {
            {
                let points = polygon_points(&hit.points);
                let top = hit.points.iter().map(|point| point.y).fold(f64::NEG_INFINITY, f64::max);
                let center_x = hit.points.iter().map(|point| point.x).sum::<f64>()
                    / hit.points.len().max(1) as f64;
                let label_y = if top.is_finite() { top - label_offset } else { 0.0 };
                let red = hit.deficit_mm > 0.0;
                let (severity, outline_class, label_class, label) = if red {
                    (
                        "red",
                        "fill-none stroke-destructive stroke-[0.5] pointer-events-none",
                        "fill-destructive font-mono pointer-events-none",
                        format!("-{:.1} mm", hit.deficit_mm),
                    )
                } else {
                    (
                        "amber",
                        "fill-none stroke-warning stroke-[0.5] pointer-events-none",
                        "fill-warning font-mono pointer-events-none",
                        format!("{:.1} mm", -hit.deficit_mm),
                    )
                };
                rsx! {
                    g {
                        key: "live-hit:{hit.part_id}",
                        "data-live-hit": severity,
                        "data-part-id": "{hit.part_id}",
                        "aria-hidden": "true",
                        polygon { points: "{points}", class: outline_class }
                        text {
                            transform: "translate({center_x},{label_y}) scale(1,-1)",
                            text_anchor: "middle",
                            class: label_class,
                            style: "font-size:{label_font}px",
                            x: "0",
                            y: "0",
                            "{label}"
                        }
                    }
                }
            }
        }
    }
}
