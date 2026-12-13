//! Ephemeral fast-path mechanical resolution for continuous parametric sliders.
//!
//! Applies a typed [`MechanicalPreviewPatch`] to a cloned configuration and
//! runs outline prep, architecture compilation, joints, ports, and sculpting
//! `BodyOp`s while skipping finalization, DFM, motion, descriptor, and
//! live-placement stages. Never mutates the caller's `ProjectDoc` and never
//! feeds canonical `core/` geometry, STEP/STL exports, or qualification.

use crate::mechanical::inputs::{effective_document_with_contours, wants_wireless_battery};
use crate::mechanical::outline_prep::preview_automatic_battery;
use crate::mechanical::part_geometry::rotated_battery_exit;
use crate::mechanical::profiles::{
    default_plate_foam_thickness, inferred_switch_family, is_switch_position, switch_mounting_datum,
};
use crate::mechanical::stack::dimensions_are_valid;
use boardstudio_model::mechanical::change::MechanicalTarget;
use boardstudio_model::model::{
    BoardContours, CaseIR, CaseOutlineProjection, Contour, EnclosureArchitecture,
    MechanicalBattery, MechanicalConfiguration, MechanicalStackLayer, MechanicalSwitchFamily,
    Pose3, ProjectDoc, Severity, Vec2, normalize_battery_angle_deg, require_finite_nonnegative,
    require_finite_positive,
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

/// Contour vertex count above which XY-offset preview simplification applies.
const DENSE_CONTOUR_THRESHOLD: usize = 256;

/// Typed ephemeral preview override for continuous parametric sliders.
///
/// Evaluated purely in `mechanical-worker` without mutating `Session::accepted`
/// or Undo history. Out-of-range or architecture-inapplicable values return
/// `Err` rather than clamping silently.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MechanicalPreviewPatch {
    WallThickness(f64),
    BottomThickness(f64),
    Clearance(f64),
    PlateThickness(f64),
    TypingAngleDeg(f64),
    TentingAngleDeg(f64),
    FrontChinHeightMm(Option<f64>),
    TopChamferMm(f64),
    BottomChamferMm(f64),
    BezelTopHeightMm(f64),
    TrayRimHeightMm(Option<f64>),
    BatteryAngleDeg(f64),
}

/// Preview-only compilation options for [`resolve_preview_bodies`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewCompileOptions {
    /// Preview-only chord simplification tolerance (`> 0.0` enables bounded
    /// Douglas-Peucker on contours with `> 256` vertices for `WallThickness`
    /// and `Clearance` patches; `0.0` disables). Strictly ephemeral — never
    /// enters accepted `ProjectDoc`, `MechanicalAssembly`, STEP, STL, or
    /// qualification.
    pub xy_outline_simplify_mm: f64,
}

/// Lightweight output of [`resolve_preview_bodies`] carrying only what the
/// Tier 1 body mesher and live 3D viewport need to render a parametric tick.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewCompileOutput {
    /// Compiled case bodies (`BodyOp`s and poses) ready for `mesh_body`.
    pub bodies: Vec<CaseIR>,
    /// Resolved battery envelope after applying the patch (including any
    /// automatic placement or rotated cable exit).
    pub battery: Option<MechanicalBattery>,
    /// Sloped 3D pose of the battery when recessed along a tilted underside.
    pub battery_pose: Option<Pose3>,
    /// Vertical layer stack (`z` and `thickness`) for battery Z placement and exploded views.
    pub stack: Vec<MechanicalStackLayer>,
    /// Whether any error diagnostic blocked valid case generation.
    pub blocked: bool,
    /// First blocking diagnostic message from the preview resolve, if any.
    pub summary_diagnostic: Option<String>,
}

/// Compile Tier 1 `CaseIR` bodies for an ephemeral [`MechanicalPreviewPatch`]
/// without mutating `document` or running finalization / DFM / qualification.
///
/// For `SameBoardLayout` mirror pairs, callers should pass a document projected
/// with `project_document` (matching `resolve_accepted`).
pub fn resolve_preview_bodies(
    document: &ProjectDoc,
    contours: &[BoardContours],
    target: &MechanicalTarget,
    patch: &MechanicalPreviewPatch,
    options: &PreviewCompileOptions,
) -> Result<PreviewCompileOutput, String> {
    resolve_preview_bodies_with_outline(document, contours, target, None, patch, options)
}

/// Variant of [`resolve_preview_bodies`] that reuses an already-resolved
/// `accepted_outline` projection when the caller caches one.
pub fn resolve_preview_bodies_with_outline(
    document: &ProjectDoc,
    contours: &[BoardContours],
    target: &MechanicalTarget,
    outline: Option<&CaseOutlineProjection>,
    patch: &MechanicalPreviewPatch,
    options: &PreviewCompileOptions,
) -> Result<PreviewCompileOutput, String> {
    require_finite_nonnegative(options.xy_outline_simplify_mm, "XY outline simplification")?;
    let (mut effective, board_contours) =
        effective_document_with_contours(document, target, contours)?;
    let mut config = effective.mechanical.clone().ok_or_else(|| {
        "The selected target has no effective mechanical configuration.".to_owned()
    })?;
    apply_preview_patch(&effective, &board_contours, &mut config, patch)?;
    effective.mechanical = Some(config);

    let simplify_xy_eps = matches!(
        patch,
        MechanicalPreviewPatch::WallThickness(_) | MechanicalPreviewPatch::Clearance(_)
    )
    .then_some(options.xy_outline_simplify_mm)
    .filter(|eps| *eps > 0.0);

    let assembly =
        crate::resolve::resolve_preview(&effective, &board_contours, outline, simplify_xy_eps);
    let blocked = assembly.generation_blocked
        || assembly
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error);
    let summary_diagnostic = assembly
        .diagnostics
        .iter()
        .find(|d| d.severity == Severity::Error)
        .or_else(|| blocked.then(|| assembly.diagnostics.first()).flatten())
        .map(|d| d.message.clone());

    Ok(PreviewCompileOutput {
        bodies: assembly.case.bodies,
        battery: assembly.battery,
        battery_pose: assembly.battery_pose,
        stack: assembly.stack,
        blocked,
        summary_diagnostic,
    })
}

fn switch_family_for_config(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
) -> Option<MechanicalSwitchFamily> {
    let mut profile_families = config.profiles.iter().filter_map(|p| p.switch_family);
    if let Some(first) = profile_families.next()
        && profile_families.all(|family| family == first)
    {
        return Some(first);
    }
    let board = document.boards.iter().find(|b| b.id == config.board_id)?;
    let mut inferred = document
        .parts
        .iter()
        .filter(|part| board.part_ids.contains(&part.id))
        .filter_map(|part| {
            let def = document
                .definitions
                .iter()
                .find(|d| d.id == part.definition_id)?;
            is_switch_position(part, def).then(|| {
                def.mechanical_profile
                    .as_ref()
                    .and_then(|p| p.switch_family)
                    .or_else(|| inferred_switch_family(part, def))
            })?
        });
    let first = inferred.next()?;
    inferred
        .all(|family| switch_mounting_datum(family) == switch_mounting_datum(first))
        .then_some(first)
}

fn apply_preview_patch(
    document: &ProjectDoc,
    contours: &[Contour],
    config: &mut MechanicalConfiguration,
    patch: &MechanicalPreviewPatch,
) -> Result<(), String> {
    match *patch {
        MechanicalPreviewPatch::WallThickness(value) => {
            require_finite_positive(value, "Wall thickness")?;
            config.wall_thickness = value;
        }
        MechanicalPreviewPatch::BottomThickness(value) => {
            require_finite_positive(value, "Bottom thickness")?;
            config.bottom_thickness = value;
        }
        MechanicalPreviewPatch::Clearance(value) => {
            require_finite_nonnegative(value, "Clearance")?;
            config.clearance = value;
        }
        MechanicalPreviewPatch::PlateThickness(value) => {
            require_finite_positive(value, "Plate thickness")?;
            let previous_thickness = config.plate_thickness;
            config.plate_thickness = value;
            if let Some(family) = switch_family_for_config(document, config) {
                let datum = switch_mounting_datum(family);
                let previous_gap = datum - previous_thickness;
                config.plate_to_pcb = datum - value;
                for profile in &mut config.profiles {
                    if profile.switch_family == Some(family) {
                        profile.plate_to_pcb = config.plate_to_pcb;
                    }
                }
                if config.plate_foam_thickness > 0.0
                    && (config.plate_foam_thickness - default_plate_foam_thickness(previous_gap))
                        .abs()
                        < 0.001
                {
                    config.plate_foam_thickness = default_plate_foam_thickness(config.plate_to_pcb);
                }
            }
        }
        MechanicalPreviewPatch::TypingAngleDeg(angle) => {
            config.exterior_profile.typing_angle_deg = angle;
            config.exterior_profile.validate()?;
        }
        MechanicalPreviewPatch::TentingAngleDeg(angle) => {
            config.exterior_profile.tenting_angle_deg = if angle == 0.0 { 0.0 } else { angle };
            config.exterior_profile.validate()?;
        }
        MechanicalPreviewPatch::FrontChinHeightMm(height) => {
            config.exterior_profile.front_chin_height_mm = height;
            config.exterior_profile.validate()?;
        }
        MechanicalPreviewPatch::TopChamferMm(chamfer) => {
            config.exterior_profile.top_chamfer_mm = chamfer;
            config.exterior_profile.validate()?;
        }
        MechanicalPreviewPatch::BottomChamferMm(chamfer) => {
            config.exterior_profile.bottom_chamfer_mm = chamfer;
            config.exterior_profile.validate()?;
        }
        MechanicalPreviewPatch::BezelTopHeightMm(height) => {
            let two_piece = match &mut config.architecture {
                EnclosureArchitecture::TopMount { two_piece }
                | EnclosureArchitecture::BottomMount { two_piece }
                | EnclosureArchitecture::IntegratedPlate { two_piece }
                | EnclosureArchitecture::TwoPiece { spec: two_piece }
                | EnclosureArchitecture::Gasket {
                    two_piece: Some(two_piece),
                    ..
                } => two_piece,
                _ => return Err("Bezel top height requires a two-piece architecture.".into()),
            };
            two_piece.bezel_top_height = height;
            config.architecture.validate()?;
        }
        MechanicalPreviewPatch::TrayRimHeightMm(rim_height) => {
            let EnclosureArchitecture::Tray { rim_height_mm, .. } = &mut config.architecture else {
                return Err("Tray rim height requires a Tray architecture.".into());
            };
            *rim_height_mm = rim_height;
            config.architecture.validate()?;
        }
        MechanicalPreviewPatch::BatteryAngleDeg(angle) => {
            if !angle.is_finite() || !(-360.0..=360.0).contains(&angle) {
                return Err(
                    "Battery angle must be finite and between -360 and 360 degrees.".into(),
                );
            }
            if config.battery.is_none()
                && wants_wireless_battery(document)
                && dimensions_are_valid(config)
            {
                config.battery = preview_automatic_battery(document, config, contours, None);
            }
            let battery = config
                .battery
                .as_mut()
                .ok_or_else(|| "Battery angle requires an active battery envelope.".to_owned())?;
            let next = normalize_battery_angle_deg(angle);
            battery.cable_exit = rotated_battery_exit(battery, next);
            battery.angle_deg = next;
        }
    }
    Ok(())
}

/// Ephemeral bounded Douglas-Peucker simplification for preview XY-offset runs.
/// Only contours exceeding `DENSE_CONTOUR_THRESHOLD` vertices are simplified.
pub(crate) fn simplify_contours_if_dense(contours: &[Contour], eps: f64) -> Cow<'_, [Contour]> {
    if !eps.is_finite()
        || eps <= 0.0
        || !contours
            .iter()
            .any(|contour| contour.points.len() > DENSE_CONTOUR_THRESHOLD)
    {
        return Cow::Borrowed(contours);
    }
    let mut changed = false;
    let out: Vec<Contour> = contours
        .iter()
        .map(|contour| {
            if contour.points.len() > DENSE_CONTOUR_THRESHOLD
                && let Some(points) = simplify_closed_ring(&contour.points, eps)
                && crate::case::valid_opening_polygon(&points)
            {
                changed = true;
                Contour {
                    hole: contour.hole,
                    points,
                }
            } else {
                contour.clone()
            }
        })
        .collect();
    if changed {
        Cow::Owned(out)
    } else {
        Cow::Borrowed(contours)
    }
}

fn rdp_simplify_open(points: &[Vec2], eps: f64) -> Vec<Vec2> {
    if points.len() <= 2 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0usize, points.len() - 1)];
    let eps2 = eps * eps;
    while let Some((start, end)) = stack.pop() {
        if end <= start + 1 {
            continue;
        }
        let (ax, ay) = (points[start].x, points[start].y);
        let (dx, dy) = (points[end].x - ax, points[end].y - ay);
        let len2 = dx * dx + dy * dy;
        let mut furthest = start;
        let mut furthest_d2 = 0.0;
        for (relative, point) in points[start + 1..end].iter().enumerate() {
            let index = start + 1 + relative;
            let d2 = if len2 > 0.0 {
                let t = (((point.x - ax) * dx + (point.y - ay) * dy) / len2).clamp(0.0, 1.0);
                let (px, py) = (ax + t * dx - point.x, ay + t * dy - point.y);
                px * px + py * py
            } else {
                let (px, py) = (ax - point.x, ay - point.y);
                px * px + py * py
            };
            if d2 > furthest_d2 {
                furthest_d2 = d2;
                furthest = index;
            }
        }
        if furthest_d2 > eps2 {
            keep[furthest] = true;
            stack.push((start, furthest));
            stack.push((furthest, end));
        }
    }
    points
        .iter()
        .enumerate()
        .filter(|(index, _)| keep[*index])
        .map(|(_, point)| *point)
        .collect()
}

fn simplify_closed_ring(ring: &[Vec2], eps: f64) -> Option<Vec<Vec2>> {
    if ring.len() <= 4 {
        return None;
    }
    let mut split = 1;
    let mut split_d2 = 0.0;
    for (index, point) in ring.iter().enumerate().skip(1) {
        let d2 = (point.x - ring[0].x).powi(2) + (point.y - ring[0].y).powi(2);
        if d2 > split_d2 {
            split_d2 = d2;
            split = index;
        }
    }
    if split_d2 <= 0.0 {
        return None;
    }
    let mut chain = Vec::with_capacity(ring.len() + 1);
    for offset in 0..=ring.len() {
        chain.push(ring[(split + offset) % ring.len()]);
    }
    let mut simplified = rdp_simplify_open(&chain, eps);
    simplified.pop();
    if simplified.len() < 3 || simplified.len() >= ring.len() {
        return None;
    }
    Some(simplified)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanical::ClosureProposalCache;
    use crate::resolve::resolve_accepted;
    use crate::test_support::*;
    use boardstudio_model::model::{
        BodyOp, ExteriorProfileSpec, PlateMethod, TrayProfile, TwoPieceSpec,
    };

    fn board_contours(board_id: &str, contours: Vec<Contour>) -> Vec<BoardContours> {
        vec![BoardContours {
            board_id: board_id.to_owned(),
            contours,
        }]
    }

    fn tray_fixture() -> (ProjectDoc, Vec<BoardContours>) {
        let contours = vec![rectangle(0.0, 0.0, 120.0, 60.0)];
        let mut doc = switch_document(Vec::new(), Vec::new());
        let mut cfg = configuration("board");
        cfg.method = PlateMethod::Cnc;
        cfg.architecture = EnclosureArchitecture::Tray {
            profile: TrayProfile::Recessed,
            rim_height_mm: Some(9.0),
        };
        cfg.exterior_profile = ExteriorProfileSpec {
            typing_angle_deg: 5.0,
            tenting_angle_deg: 0.0,
            front_chin_height_mm: Some(12.0),
            top_chamfer_mm: 0.5,
            bottom_chamfer_mm: 0.5,
            cherry_lip: None,
        };
        let mut cell = battery();
        cell.at = Vec2 { x: 60.0, y: 30.0 };
        cell.cable_exit = Vec2 { x: 75.0, y: 30.0 };
        cell.angle_deg = 0.0;
        cell.recess_in_wedge = true;
        cell.follow_underside = true;
        cfg.battery = Some(cell);
        doc.mechanical = Some(cfg);
        (doc, board_contours("board", contours))
    }

    fn two_piece_fixture() -> (ProjectDoc, Vec<BoardContours>) {
        let (mut doc, contours) = tray_fixture();
        let cfg = doc.mechanical.as_mut().expect("config");
        cfg.architecture = EnclosureArchitecture::TwoPiece {
            spec: TwoPieceSpec {
                bezel_top_height: 8.0,
                bezel_margin: 2.0,
                bezel_overhang: 1.5,
                parting_seam_z: None,
                lip: None,
                blocker: None,
            },
        };
        (doc, contours)
    }

    fn find_body<'a>(bodies: &'a [CaseIR], id: &str) -> &'a CaseIR {
        bodies
            .iter()
            .find(|ir| ir.body.id == id)
            .unwrap_or_else(|| panic!("missing body {id}"))
    }

    #[test]
    fn noop_equivalent_patch_matches_resolve_accepted_body_order_and_ops() {
        let (doc, bc) = tray_fixture();
        let snapshot = doc.clone();
        let target = MechanicalTarget::Board {
            board_id: "board".into(),
        };
        let mut proposals = ClosureProposalCache::default();
        let (accepted_asm, _) = resolve_accepted(&doc, &bc[0].contours, None, &mut proposals);

        let current_wall = doc.mechanical.as_ref().expect("cfg").wall_thickness;
        let out = resolve_preview_bodies(
            &doc,
            &bc,
            &target,
            &MechanicalPreviewPatch::WallThickness(current_wall),
            &PreviewCompileOptions {
                xy_outline_simplify_mm: 0.0,
            },
        )
        .expect("preview succeeds");

        assert_eq!(doc, snapshot, "input document must remain untouched");
        let expected_ids: Vec<&str> = accepted_asm
            .case
            .bodies
            .iter()
            .map(|ir| ir.body.id.as_str())
            .collect();
        let actual_ids: Vec<&str> = out.bodies.iter().map(|ir| ir.body.id.as_str()).collect();
        assert_eq!(actual_ids, expected_ids);
        for (actual, expected) in out.bodies.iter().zip(&accepted_asm.case.bodies) {
            assert_eq!(
                actual.body.ops, expected.body.ops,
                "body {}",
                actual.body.id
            );
        }
        assert_eq!(out.battery, accepted_asm.battery);
        assert_eq!(out.battery_pose, accepted_asm.battery_pose);
        assert_eq!(out.stack, accepted_asm.stack);
        assert_eq!(out.blocked, accepted_asm.generation_blocked);
    }

    #[test]
    fn every_patch_variant_updates_expected_body_ops_or_battery() {
        let target = MechanicalTarget::Board {
            board_id: "board".into(),
        };
        let opts = PreviewCompileOptions::default();

        // Tray fixture covers 11 of 12 variants.
        let (tray_doc, tray_bc) = tray_fixture();
        let tray_cfg = tray_doc.mechanical.as_ref().expect("cfg").clone();
        let base_tray = resolve_preview_bodies(
            &tray_doc,
            &tray_bc,
            &target,
            &MechanicalPreviewPatch::WallThickness(tray_cfg.wall_thickness),
            &opts,
        )
        .expect("base tray");

        let check_diff =
            |doc: &ProjectDoc,
             bc: &[BoardContours],
             base: &PreviewCompileOutput,
             patch: MechanicalPreviewPatch,
             assert_fn: fn(&PreviewCompileOutput, &PreviewCompileOutput)| {
                let doc_before = doc.clone();
                let patched =
                    resolve_preview_bodies(doc, bc, &target, &patch, &opts).expect("patched");
                assert_eq!(*doc, doc_before);
                assert_fn(base, &patched);
            };

        check_diff(
            &tray_doc,
            &tray_bc,
            &base_tray,
            MechanicalPreviewPatch::WallThickness(tray_cfg.wall_thickness + 1.5),
            |base, next| {
                assert_ne!(
                    find_body(&base.bodies, "bottom").body.ops,
                    find_body(&next.bodies, "bottom").body.ops,
                    "wall thickness must change shell ring offset"
                );
            },
        );
        check_diff(
            &tray_doc,
            &tray_bc,
            &base_tray,
            MechanicalPreviewPatch::BottomThickness(tray_cfg.bottom_thickness + 1.5),
            |base, next| {
                assert_ne!(
                    find_body(&base.bodies, "bottom").body.ops,
                    find_body(&next.bodies, "bottom").body.ops
                );
                assert_ne!(base.stack, next.stack);
            },
        );
        check_diff(
            &tray_doc,
            &tray_bc,
            &base_tray,
            MechanicalPreviewPatch::Clearance(tray_cfg.clearance + 0.8),
            |base, next| {
                assert_ne!(
                    find_body(&base.bodies, "bottom").body.ops,
                    find_body(&next.bodies, "bottom").body.ops
                );
            },
        );
        check_diff(
            &tray_doc,
            &tray_bc,
            &base_tray,
            MechanicalPreviewPatch::PlateThickness(tray_cfg.plate_thickness + 0.5),
            |base, next| {
                assert_ne!(
                    find_body(&base.bodies, "plate").body.ops,
                    find_body(&next.bodies, "plate").body.ops
                );
                assert_ne!(base.stack, next.stack);
            },
        );
        check_diff(
            &tray_doc,
            &tray_bc,
            &base_tray,
            MechanicalPreviewPatch::TypingAngleDeg(9.0),
            |base, next| {
                let clip_before = find_body(&base.bodies, "bottom")
                    .body
                    .ops
                    .iter()
                    .find(|op| matches!(op, BodyOp::ClipPlane { .. }));
                let clip_after = find_body(&next.bodies, "bottom")
                    .body
                    .ops
                    .iter()
                    .find(|op| matches!(op, BodyOp::ClipPlane { .. }));
                assert_ne!(clip_before, clip_after);
            },
        );
        check_diff(
            &tray_doc,
            &tray_bc,
            &base_tray,
            MechanicalPreviewPatch::TentingAngleDeg(4.0),
            |base, next| {
                let clip_before = find_body(&base.bodies, "bottom")
                    .body
                    .ops
                    .iter()
                    .find(|op| matches!(op, BodyOp::ClipPlane { .. }));
                let clip_after = find_body(&next.bodies, "bottom")
                    .body
                    .ops
                    .iter()
                    .find(|op| matches!(op, BodyOp::ClipPlane { .. }));
                assert_ne!(clip_before, clip_after);
            },
        );
        check_diff(
            &tray_doc,
            &tray_bc,
            &base_tray,
            MechanicalPreviewPatch::FrontChinHeightMm(Some(16.0)),
            |base, next| {
                let clip_before = find_body(&base.bodies, "bottom")
                    .body
                    .ops
                    .iter()
                    .find(|op| matches!(op, BodyOp::ClipPlane { .. }));
                let clip_after = find_body(&next.bodies, "bottom")
                    .body
                    .ops
                    .iter()
                    .find(|op| matches!(op, BodyOp::ClipPlane { .. }));
                assert_ne!(clip_before, clip_after);
            },
        );
        check_diff(
            &tray_doc,
            &tray_bc,
            &base_tray,
            MechanicalPreviewPatch::BottomChamferMm(1.2),
            |base, next| {
                assert_ne!(
                    find_body(&base.bodies, "bottom").body.ops,
                    find_body(&next.bodies, "bottom").body.ops
                );
            },
        );
        check_diff(
            &tray_doc,
            &tray_bc,
            &base_tray,
            MechanicalPreviewPatch::TrayRimHeightMm(Some(14.0)),
            |base, next| {
                assert_ne!(
                    find_body(&base.bodies, "bottom").body.ops,
                    find_body(&next.bodies, "bottom").body.ops
                );
            },
        );
        check_diff(
            &tray_doc,
            &tray_bc,
            &base_tray,
            MechanicalPreviewPatch::BatteryAngleDeg(90.0),
            |base, next| {
                let b0 = base.battery.as_ref().expect("battery");
                let b1 = next.battery.as_ref().expect("battery");
                assert_ne!(b0.angle_deg, b1.angle_deg);
                assert_ne!(b0.cable_exit, b1.cable_exit);
                assert_ne!(base.battery_pose, next.battery_pose);
                assert_ne!(
                    find_body(&base.bodies, "bottom").body.ops,
                    find_body(&next.bodies, "bottom").body.ops
                );
            },
        );

        // TwoPiece fixture covers TopChamferMm (on top-case) and BezelTopHeightMm.
        let (tp_doc, tp_bc) = two_piece_fixture();
        let tp_cfg = tp_doc.mechanical.as_ref().expect("cfg").clone();
        let base_tp = resolve_preview_bodies(
            &tp_doc,
            &tp_bc,
            &target,
            &MechanicalPreviewPatch::TopChamferMm(tp_cfg.exterior_profile.top_chamfer_mm),
            &opts,
        )
        .expect("base two-piece");

        check_diff(
            &tp_doc,
            &tp_bc,
            &base_tp,
            MechanicalPreviewPatch::TopChamferMm(1.25),
            |base, next| {
                let chamfer_before = find_body(&base.bodies, "top-case")
                    .body
                    .ops
                    .iter()
                    .find(|op| matches!(op, BodyOp::PerimeterChamfer { .. }));
                let chamfer_after = find_body(&next.bodies, "top-case")
                    .body
                    .ops
                    .iter()
                    .find(|op| matches!(op, BodyOp::PerimeterChamfer { .. }));
                assert_ne!(chamfer_before, chamfer_after);
            },
        );
        check_diff(
            &tp_doc,
            &tp_bc,
            &base_tp,
            MechanicalPreviewPatch::BezelTopHeightMm(13.0),
            |base, next| {
                assert_ne!(
                    find_body(&base.bodies, "top-case").body.ops,
                    find_body(&next.bodies, "top-case").body.ops
                );
            },
        );
    }

    #[test]
    fn rejects_out_of_range_and_inapplicable_patches_without_clamping() {
        let (doc, bc) = tray_fixture();
        let target = MechanicalTarget::Board {
            board_id: "board".into(),
        };
        let opts = PreviewCompileOptions::default();

        for bad in [
            MechanicalPreviewPatch::WallThickness(0.0),
            MechanicalPreviewPatch::WallThickness(-1.0),
            MechanicalPreviewPatch::WallThickness(f64::NAN),
            MechanicalPreviewPatch::BottomThickness(0.0),
            MechanicalPreviewPatch::Clearance(-0.1),
            MechanicalPreviewPatch::PlateThickness(f64::INFINITY),
            MechanicalPreviewPatch::TypingAngleDeg(-0.5),
            MechanicalPreviewPatch::TypingAngleDeg(15.5),
            MechanicalPreviewPatch::TentingAngleDeg(21.0),
            MechanicalPreviewPatch::TentingAngleDeg(-21.0),
            MechanicalPreviewPatch::FrontChinHeightMm(Some(0.0)),
            MechanicalPreviewPatch::TopChamferMm(-0.1),
            MechanicalPreviewPatch::BottomChamferMm(f64::NAN),
            MechanicalPreviewPatch::TrayRimHeightMm(Some(0.0)),
            MechanicalPreviewPatch::BatteryAngleDeg(361.0),
            MechanicalPreviewPatch::BezelTopHeightMm(8.0),
        ] {
            assert!(
                resolve_preview_bodies(&doc, &bc, &target, &bad, &opts).is_err(),
                "expected Err for {bad:?}"
            );
        }

        let (tp_doc, tp_bc) = two_piece_fixture();
        assert!(
            resolve_preview_bodies(
                &tp_doc,
                &tp_bc,
                &target,
                &MechanicalPreviewPatch::TrayRimHeightMm(Some(9.0)),
                &opts,
            )
            .is_err()
        );
    }

    #[test]
    fn dense_contour_simplification_applies_only_to_xy_offset_patches_and_reports_timing() {
        let mut points = Vec::new();
        let n = 600usize;
        for i in 0..n {
            let t = (i as f64 / n as f64) * std::f64::consts::TAU;
            // Rounded superellipse-like perimeter with >256 vertices.
            points.push(Vec2 {
                x: 100.0 + 90.0 * t.cos() + 2.0 * (3.0 * t).cos(),
                y: 50.0 + 40.0 * t.sin() + 1.0 * (2.0 * t).sin(),
            });
        }
        let dense_contours = vec![Contour {
            hole: false,
            points,
        }];
        let mut doc = switch_document(
            (0..42)
                .map(|i| {
                    let row = i / 14;
                    let col = i % 14;
                    part_at(
                        &format!("sw-{i}"),
                        "sw",
                        20.0 + col as f64 * 12.0,
                        20.0 + row as f64 * 14.0,
                    )
                })
                .collect(),
            vec![generator_definition(
                "sw",
                "ceoloide/switch_mx",
                serde_json::json!({}),
            )],
        );
        let mut cfg = configuration("board");
        cfg.exterior_profile.typing_angle_deg = 5.0;
        doc.mechanical = Some(cfg);
        let bc = board_contours("board", dense_contours.clone());
        let target = MechanicalTarget::Board {
            board_id: "board".into(),
        };

        let simplified = simplify_contours_if_dense(&dense_contours, 0.05);
        assert!(
            simplified[0].points.len() < dense_contours[0].points.len(),
            "dense >256-vert contour should simplify"
        );

        let start_xy = std::time::Instant::now();
        let xy_out = resolve_preview_bodies(
            &doc,
            &bc,
            &target,
            &MechanicalPreviewPatch::WallThickness(2.5),
            &PreviewCompileOptions {
                xy_outline_simplify_mm: 0.05,
            },
        )
        .expect("dense XY preview");
        let xy_ms = start_xy.elapsed().as_secs_f64() * 1000.0;

        let start_sculpt = std::time::Instant::now();
        let sculpt_out = resolve_preview_bodies(
            &doc,
            &bc,
            &target,
            &MechanicalPreviewPatch::TypingAngleDeg(6.0),
            &PreviewCompileOptions {
                xy_outline_simplify_mm: 0.05,
            },
        )
        .expect("dense sculpt preview");
        let sculpt_ms = start_sculpt.elapsed().as_secs_f64() * 1000.0;

        assert!(!xy_out.bodies.is_empty());
        assert!(!sculpt_out.bodies.is_empty());
        // TypingAngleDeg must NOT simplify the canonical contours passed to CaseIR.
        let unsimplified_outer = &find_body(&sculpt_out.bodies, "bottom").contours[0];
        let simplified_outer = &find_body(&xy_out.bodies, "bottom").contours[0];
        assert!(unsimplified_outer.points.len() >= dense_contours[0].points.len());
        assert!(simplified_outer.points.len() < unsimplified_outer.points.len());

        eprintln!(
            "[preview bench] 42-switch 600-vert outline: xy_simplified={xy_ms:.2} ms, sculpt={sculpt_ms:.2} ms"
        );
    }
}
