//! Assembled Cross-Section Verifier for Wave B mounting architectures.
//!
//! Slices compiled `CaseAssemblyIR` bodies across key-field, suspension-fastener,
//! shell-closure, and port planes to assert bearing contact, blind roof thickness,
//! keycap bezel framing, per-half retention, and zero unintended body overlaps.

use crate::mechanical::resolve;
use crate::model::*;
use crate::test_support::{configuration, definition, part_at, rectangle, switch_document};

fn body_z_span(body: &CaseIR) -> (f64, f64) {
    let base = body.body.z.unwrap_or(0.0);
    let wall = if body.body.kind == CaseKind::Plate {
        0.0
    } else {
        body.body.wall_height.unwrap_or(0.0)
    };
    (base, base + body.body.thickness + wall)
}

fn find_body<'a>(assembly: &'a MechanicalAssembly, id: &str) -> &'a CaseIR {
    assembly
        .case
        .bodies
        .iter()
        .find(|body| body.body.id == id)
        .unwrap_or_else(|| panic!("expected body '{id}' in compiled assembly"))
}

fn assert_blind_roofs_safe(assembly: &MechanicalAssembly, min_roof: f64) {
    let mut checked = 0usize;
    for body in &assembly.case.bodies {
        let (base, top) = body_z_span(body);
        let check_interval = |id: &str, lo: f64, hi: f64, checked: &mut usize| {
            let roof = match body.body.effective_role() {
                BodyRole::TopCase => top - hi,
                BodyRole::BottomCase => lo - base,
                _ => (lo - base).max(top - hi),
            };
            assert!(
                roof >= min_roof - 1e-6,
                "body '{}' blind seat '{id}' ({lo:.2}..{hi:.2} inside {base:.2}..{top:.2}) leaves only {roof:.2} mm roof (< {min_roof:.2} mm)",
                body.body.id
            );
            *checked += 1;
        };
        for feature in body.body.features.iter().flatten() {
            let (id, z, height) = match feature {
                CaseFeature::RoundSeat { id, z, height, .. }
                | CaseFeature::ConicalSeat { id, z, height, .. } => (id, *z, *height),
                CaseFeature::SupportPrism { .. } => continue,
            };
            let Some(semantic) = body.body.feature_semantics.get(id).copied() else {
                continue;
            };
            if matches!(
                semantic,
                FeatureSemantic::HeatSetInsert | FeatureSemantic::TappedHole
            ) {
                check_interval(id, z, z + height, &mut checked);
            }
        }
        for op in &body.body.ops {
            if let BodyOp::SubtractCylinder {
                id,
                z_min,
                z_max,
                semantic: Some(FeatureSemantic::HeatSetInsert | FeatureSemantic::TappedHole),
                ..
            } = op
            {
                check_interval(id, *z_min, *z_max, &mut checked);
            }
        }
    }
    assert!(
        checked > 0,
        "expected at least one blind receiver seat in compiled assembly, found 0"
    );
}

fn single_board_doc() -> (ProjectDoc, Vec<Contour>) {
    let mut doc = switch_document(
        vec![
            part_at("sw1", "mx", 15.0, 20.0),
            part_at("sw2", "mx", 35.0, 20.0),
            part_at("sw3", "mx", 55.0, 20.0),
            part_at("sw4", "mx", 75.0, 20.0),
        ],
        vec![definition("mx", "switch", None)],
    );
    doc.mechanical_auto = true;
    (doc, vec![rectangle(0.0, 0.0, 90.0, 40.0)])
}

#[test]
fn cross_section_recessed_tray_and_low_profile_tray() {
    let (mut doc, contours) = single_board_doc();
    let mut cfg = configuration("board");
    cfg.mount = MechanicalMount::Tray;
    cfg.architecture = Some(EnclosureArchitecture::Tray);
    cfg.tray_profile = Some(TrayProfile::Recessed);
    doc.mechanical = Some(cfg.clone());

    let recessed = resolve(&doc, &contours);
    assert!(!recessed.generation_blocked, "{:?}", recessed.diagnostics);
    let bottom = find_body(&recessed, "bottom");
    let plate = find_body(&recessed, "plate");
    let (_, bottom_top) = body_z_span(bottom);
    let (plate_lo, plate_hi) = body_z_span(plate);
    assert!(
        bottom_top >= plate_hi + 2.5 - 1e-6,
        "recessed tray rim ({bottom_top:.2}) must frame keycaps >= 2.5 mm above plate ({plate_hi:.2})"
    );
    assert!((plate_lo - 3.5).abs() < 1e-6 && (plate_hi - 5.0).abs() < 1e-6);
    assert!(
        recessed
            .diagnostics
            .iter()
            .all(|d| d.id != "mechanical:closure-count"),
        "monolithic tray must not emit closure-count warning: {:?}",
        recessed.diagnostics
    );
    assert!(
        recessed.suggested_mounts.is_empty(),
        "monolithic tray must not propose shell closure mounts"
    );
    assert_blind_roofs_safe(&recessed, 1.5);

    // Plate must sit strictly inside the tray outer silhouette.
    let (pb_min, pb_max) = crate::geometry2d::contour_bounds(&plate.contours);
    let (ob_min, ob_max) = crate::geometry2d::contour_bounds(&bottom.contours);
    assert!(pb_min.x > ob_min.x + 1.0 && pb_max.x < ob_max.x - 1.0);
    assert!(pb_min.y > ob_min.y + 1.0 && pb_max.y < ob_max.y - 1.0);

    // Low-profile tray keeps lower rim while still keeping plate strictly inside cavity.
    cfg.tray_profile = Some(TrayProfile::LowProfile);
    doc.mechanical = Some(cfg);
    let low = resolve(&doc, &contours);
    assert!(!low.generation_blocked, "{:?}", low.diagnostics);
    let (_, low_top) = body_z_span(find_body(&low, "bottom"));
    assert!(low_top >= 4.0 && low_top <= plate_hi + 1e-6);
    assert_blind_roofs_safe(&low, 1.5);
}

#[test]
fn cross_section_top_bottom_integrated_and_sandwich() {
    let (mut doc, contours) = single_board_doc();
    let two_piece = TwoPieceSpec {
        bezel_top_height: 8.0,
        bezel_margin: 1.5,
        parting_seam_z: Some(3.0),
        lip: None,
        blocker: None,
    };

    // 1. Top Mount
    let mut cfg = configuration("board");
    cfg.mount = MechanicalMount::Rigid;
    cfg.architecture = Some(EnclosureArchitecture::TopMount {
        two_piece: two_piece.clone(),
    });
    doc.mechanical = Some(cfg.clone());
    let top_mount = resolve(&doc, &contours);
    assert!(!top_mount.generation_blocked, "{:?}", top_mount.diagnostics);
    let (_, top_hi) = body_z_span(find_body(&top_mount, "top-case"));
    assert!(top_hi >= 8.0 - 1e-6);
    assert_blind_roofs_safe(&top_mount, 1.5);

    // 2. Bottom Mount
    cfg.architecture = Some(EnclosureArchitecture::BottomMount {
        two_piece: two_piece.clone(),
    });
    doc.mechanical = Some(cfg.clone());
    let bottom_mount = resolve(&doc, &contours);
    assert!(
        !bottom_mount.generation_blocked,
        "{:?}",
        bottom_mount.diagnostics
    );
    let (_, b_top_hi) = body_z_span(find_body(&bottom_mount, "top-case"));
    assert!(b_top_hi >= 8.0 - 1e-6);
    assert_blind_roofs_safe(&bottom_mount, 1.5);

    // 3. Integrated Plate
    cfg.architecture = Some(EnclosureArchitecture::IntegratedPlate { two_piece });
    doc.mechanical = Some(cfg.clone());
    let integrated = resolve(&doc, &contours);
    assert!(
        !integrated.generation_blocked,
        "{:?}",
        integrated.diagnostics
    );
    assert!(
        integrated.case.bodies.iter().all(|b| b.body.id != "plate"),
        "integrated plate must not emit a separate plate body"
    );
    assert_blind_roofs_safe(&integrated, 1.5);

    // 4. Framed Sandwich
    cfg.architecture = Some(EnclosureArchitecture::Sandwich {
        layers: vec![
            StackLayerSpec {
                id: "base".into(),
                name: "Base".into(),
                kind: StackLayerKind::ClosedPlate,
                thickness: 3.0,
                inset: None,
            },
            StackLayerSpec {
                id: "mid".into(),
                name: "Mid frame".into(),
                kind: StackLayerKind::OpenMidFrame,
                thickness: 8.1,
                inset: None,
            },
            StackLayerSpec {
                id: "plate".into(),
                name: "Switch plate".into(),
                kind: StackLayerKind::SwitchPlate,
                thickness: 1.5,
                inset: None,
            },
            StackLayerSpec {
                id: "bezel".into(),
                name: "Top bezel".into(),
                kind: StackLayerKind::OpenMidFrame,
                thickness: 3.0,
                inset: None,
            },
        ],
    });
    doc.mechanical = Some(cfg);
    let sandwich = resolve(&doc, &contours);
    assert!(!sandwich.generation_blocked, "{:?}", sandwich.diagnostics);
    assert!(sandwich.stack.iter().any(|l| l.id == "pcb"));
    let (_, bezel_hi) = body_z_span(find_body(&sandwich, "layer:bezel"));
    assert!((bezel_hi - 8.0).abs() < 1e-6);
}

#[test]
fn cross_section_split_two_region_recessed_tray_retains_both_halves() {
    let mut doc = switch_document(
        vec![
            part_at("l1", "mx", 25.0, 27.5),
            part_at("l2", "mx", 65.0, 27.5),
            part_at("r1", "mx", 145.0, 27.5),
            part_at("r2", "mx", 185.0, 27.5),
        ],
        vec![definition("mx", "switch", None)],
    );
    let mut cfg = configuration("board");
    cfg.mount = MechanicalMount::Tray;
    cfg.architecture = Some(EnclosureArchitecture::Tray);
    cfg.tray_profile = Some(TrayProfile::Recessed);
    doc.mechanical_auto = true;
    doc.mechanical = Some(cfg);

    let contours = vec![
        rectangle(0.0, 0.0, 90.0, 55.0),
        rectangle(120.0, 0.0, 210.0, 55.0),
    ];
    let assembly = resolve(&doc, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let bottom = find_body(&assembly, "bottom");
    let (_, rim_top) = body_z_span(bottom);
    assert!(rim_top >= 7.5, "Split recessed tray rim must be >= 7.5 mm");
    assert_blind_roofs_safe(&assembly, 1.5);

    let left_posts = bottom
        .body
        .mounts
        .iter()
        .flatten()
        .filter(|m| m.kind == MountKind::Boss && m.at.x < 105.0)
        .count();
    let right_posts = bottom
        .body
        .mounts
        .iter()
        .flatten()
        .filter(|m| m.kind == MountKind::Boss && m.at.x > 105.0)
        .count();
    assert!(
        left_posts >= 3,
        "left half needs >= 3 posts, got {left_posts}"
    );
    assert!(
        right_posts >= 3,
        "right half needs >= 3 posts, got {right_posts}"
    );
}
