//! Ephemeral fast-path mechanical resolution for continuous parametric sliders.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::geometry2d::{distance, point_segment_distance};
use crate::mechanical::{inputs, outline_prep, part_geometry, profiles as prof, stack};
use boardstudio_model::mechanical::change::MechanicalTarget;
use boardstudio_model::model as m;

/// Typed ephemeral preview override for continuous parametric sliders.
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
    /// Sandwich upper bezel/frame thickness above the switch plate (C1).
    SandwichUpperBezelThicknessMm(f64),
    /// Overlapping exterior joint dimensions (C2): each edits one field of
    /// the accepted `TwoPieceSpec.overlap` across rigid two-piece and gasket
    /// shells, matching the committed compiler exactly.
    OverlapDropMm(f64),
    OverlapSkirtThicknessMm(f64),
    OverlapRadialClearanceMm(f64),
    OverlapEdgeClearanceMm(f64),
    OverlapSeamGasketThicknessMm(f64),
    OverlapSeamGasketWidthMm(f64),
}

/// Preview-only compilation options for [`resolve_preview_bodies`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewCompileOptions {
    pub xy_outline_simplify_mm: f64,
}

/// Lightweight output of [`resolve_preview_bodies`] for the Tier 1 mesher and viewport.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewCompileOutput {
    pub bodies: Vec<m::CaseIR>,
    pub battery: Option<m::MechanicalBattery>,
    pub battery_pose: Option<m::Pose3>,
    pub stack: Vec<m::MechanicalStackLayer>,
    pub blocked: bool,
    pub summary_diagnostic: Option<String>,
}

/// Compile Tier 1 `CaseIR` bodies for an ephemeral [`MechanicalPreviewPatch`].
pub fn resolve_preview_bodies(
    doc: &m::ProjectDoc,
    contours: &[m::BoardContours],
    target: &MechanicalTarget,
    patch: &MechanicalPreviewPatch,
    options: &PreviewCompileOptions,
) -> Result<PreviewCompileOutput, String> {
    resolve_preview_bodies_with_outline(doc, contours, target, None, patch, options)
}

/// Variant of [`resolve_preview_bodies`] reusing an `accepted_outline` projection.
pub fn resolve_preview_bodies_with_outline(
    doc: &m::ProjectDoc,
    contours: &[m::BoardContours],
    target: &MechanicalTarget,
    outline: Option<&m::CaseOutlineProjection>,
    patch: &MechanicalPreviewPatch,
    opts: &PreviewCompileOptions,
) -> Result<PreviewCompileOutput, String> {
    use MechanicalPreviewPatch::*;
    use m::EnclosureArchitecture as EA;
    let ev = opts.xy_outline_simplify_mm;
    m::require_finite_nonnegative(ev, "XY outline simplification")?;
    let (mut eff, bc) = inputs::effective_document_with_contours(doc, target, contours)?;
    let mut cfg = eff
        .mechanical
        .take()
        .ok_or("No mechanical configuration.")?;
    let pos = |dst: &mut f64, v, l| m::require_finite_positive(v, l).map(|_| *dst = v);
    match *patch {
        WallThickness(v) => pos(&mut cfg.wall_thickness, v, "Wall thickness")?,
        BottomThickness(v) => pos(&mut cfg.bottom_thickness, v, "Bottom thickness")?,
        Clearance(v) => m::require_finite_nonnegative(v, "Clearance").map(|_| cfg.clearance = v)?,
        PlateThickness(v) => {
            let prev = cfg.plate_thickness;
            pos(&mut cfg.plate_thickness, v, "Plate thickness")?;
            if let Some(fam) = sw_family(doc, &cfg) {
                let d = prof::switch_mounting_datum(fam);
                cfg.plate_to_pcb = d - v;
                for p in &mut cfg.profiles {
                    if p.switch_family == Some(fam) {
                        p.plate_to_pcb = d - v;
                    }
                }
                if cfg.plate_foam_thickness > 0.0
                    && (cfg.plate_foam_thickness - prof::default_plate_foam_thickness(d - prev))
                        .abs()
                        < 0.001
                {
                    cfg.plate_foam_thickness = prof::default_plate_foam_thickness(d - v);
                }
            }
        }
        TypingAngleDeg(a) => cfg.exterior_profile.typing_angle_deg = a,
        TentingAngleDeg(a) => {
            cfg.exterior_profile.tenting_angle_deg = if a == 0.0 { 0.0 } else { a }
        }
        FrontChinHeightMm(h) => cfg.exterior_profile.front_chin_height_mm = h,
        TopChamferMm(c) => cfg.exterior_profile.top_chamfer_mm = c,
        BottomChamferMm(c) => cfg.exterior_profile.bottom_chamfer_mm = c,
        BezelTopHeightMm(h) => match &mut cfg.architecture {
            EA::TopMount { two_piece: t }
            | EA::BottomMount { two_piece: t }
            | EA::IntegratedPlate { two_piece: t }
            | EA::TwoPiece { spec: t }
            | EA::Gasket {
                two_piece: Some(t), ..
            } => t.bezel_top_height = h,
            _ => return Err("Bezel top height requires a two-piece architecture.".into()),
        },
        TrayRimHeightMm(r) => match &mut cfg.architecture {
            EA::Tray { rim_height_mm, .. } => *rim_height_mm = r,
            _ => return Err("Tray rim height requires a Tray architecture.".into()),
        },
        BatteryAngleDeg(a) => {
            if !a.is_finite() || !(-360.0..=360.0).contains(&a) {
                return Err("Battery angle must be in [-360, 360].".into());
            }
            if cfg.battery.is_none()
                && inputs::wants_wireless_battery(&eff)
                && stack::dimensions_are_valid(&cfg)
            {
                cfg.battery = outline_prep::preview_automatic_battery(&eff, &cfg, &bc, None);
            }
            let bat = cfg
                .battery
                .as_mut()
                .ok_or("Battery angle requires an active battery.")?;
            let next = m::normalize_battery_angle_deg(a);
            (bat.cable_exit, bat.angle_deg) =
                (part_geometry::rotated_battery_exit(bat, next), next);
        }
        SandwichUpperBezelThicknessMm(h) => match &mut cfg.architecture {
            EA::Sandwich { layers } => {
                *layers = crate::mechanical::datums::sandwich_set_upper_thickness(layers, h)
                    .map_err(|message| {
                        format!("Sandwich upper bezel preview rejected: {message}")
                    })?;
            }
            _ => return Err("Sandwich upper bezel requires a Sandwich architecture.".into()),
        },
        OverlapDropMm(v) => {
            let spec = overlap_spec_mut(&mut cfg, "Overlap drop")?;
            pos(&mut spec.drop_mm, v, "Overlap drop")?;
        }
        OverlapSkirtThicknessMm(v) => {
            let spec = overlap_spec_mut(&mut cfg, "Overlap skirt thickness")?;
            pos(&mut spec.skirt_thickness_mm, v, "Overlap skirt thickness")?;
        }
        OverlapRadialClearanceMm(v) => {
            let spec = overlap_spec_mut(&mut cfg, "Overlap radial clearance")?;
            m::require_finite_nonnegative(v, "Overlap radial clearance")
                .map(|_| spec.radial_clearance_mm = v)?;
        }
        OverlapEdgeClearanceMm(v) => {
            let spec = overlap_spec_mut(&mut cfg, "Overlap edge clearance")?;
            m::require_finite_nonnegative(v, "Overlap edge clearance")
                .map(|_| spec.edge_clearance_mm = v)?;
        }
        OverlapSeamGasketThicknessMm(v) => {
            let gasket = seam_gasket_spec_mut(&mut cfg, "Seam gasket thickness")?;
            pos(&mut gasket.thickness_mm, v, "Seam gasket thickness")?;
        }
        OverlapSeamGasketWidthMm(v) => {
            let gasket = seam_gasket_spec_mut(&mut cfg, "Seam gasket width")?;
            pos(&mut gasket.width_mm, v, "Seam gasket width")?;
        }
    }
    match patch {
        TypingAngleDeg(_) | TentingAngleDeg(_) | FrontChinHeightMm(_) | TopChamferMm(_)
        | BottomChamferMm(_) => cfg.exterior_profile.validate()?,
        BezelTopHeightMm(_)
        | TrayRimHeightMm(_)
        | SandwichUpperBezelThicknessMm(_)
        | OverlapDropMm(_)
        | OverlapSkirtThicknessMm(_)
        | OverlapRadialClearanceMm(_)
        | OverlapEdgeClearanceMm(_)
        | OverlapSeamGasketThicknessMm(_)
        | OverlapSeamGasketWidthMm(_) => cfg.architecture.validate()?,
        _ => {}
    }
    eff.mechanical = Some(cfg);
    // Skirt thickness and radial clearance re-offset the exterior shroud
    // perimeters like wall/clearance re-offset the frame; drop, edge, and seal
    // dimensions only move Z/groove geometry, so they reuse dense contours
    // verbatim like the other Z-only patches.
    let xy = matches!(
        patch,
        WallThickness(_) | Clearance(_) | OverlapSkirtThicknessMm(_) | OverlapRadialClearanceMm(_)
    );
    let asm = crate::resolve::resolve_preview(&eff, &bc, outline, (xy && ev > 0.0).then_some(ev));
    let err = asm
        .diagnostics
        .iter()
        .find(|d| d.severity == m::Severity::Error);
    let blocked = asm.generation_blocked || err.is_some();
    Ok(PreviewCompileOutput {
        bodies: asm.case.bodies,
        battery: asm.battery,
        battery_pose: asm.battery_pose,
        stack: asm.stack,
        blocked,
        summary_diagnostic: err
            .or_else(|| asm.diagnostics.first().filter(|_| blocked))
            .map(|d| d.message.clone()),
    })
}

/// Mutable accepted overlap spec for the four rigid two-piece variants and
/// gasket shells carrying a two-piece spec — the same spec the committed
/// `SetArchitecture` joint edits write. Flush joints and architectures without
/// a spec reject with the same field label the committed validator reports.
fn overlap_spec_mut<'a>(
    cfg: &'a mut m::MechanicalConfiguration,
    label: &str,
) -> Result<&'a mut m::ShellOverlapSpec, String> {
    use m::EnclosureArchitecture as EA;
    let spec = match &mut cfg.architecture {
        EA::TopMount { two_piece: spec }
        | EA::BottomMount { two_piece: spec }
        | EA::IntegratedPlate { two_piece: spec }
        | EA::TwoPiece { spec }
        | EA::Gasket {
            two_piece: Some(spec),
            ..
        } => spec,
        _ => {
            return Err(format!(
                "{label} requires a two-piece or gasket architecture."
            ));
        }
    };
    spec.overlap.as_mut().ok_or_else(|| {
        format!("{label} requires the Overlapping joint (the current joint is Flush).")
    })
}

/// Mutable accepted seam gasket: the overlap must exist and carry an enabled
/// gasket, matching the committed joint sliders (seal sliders only render on
/// an enabled gasket).
fn seam_gasket_spec_mut<'a>(
    cfg: &'a mut m::MechanicalConfiguration,
    label: &str,
) -> Result<&'a mut m::SeamGasketSpec, String> {
    overlap_spec_mut(cfg, label)?
        .seam_gasket
        .as_mut()
        .ok_or_else(|| format!("{label} requires an enabled seam gasket."))
}

fn sw_family(
    doc: &m::ProjectDoc,
    cfg: &m::MechanicalConfiguration,
) -> Option<m::MechanicalSwitchFamily> {
    let mut pf = cfg.profiles.iter().filter_map(|p| p.switch_family);
    if let Some(f) = pf.next()
        && pf.all(|x| x == f)
    {
        return Some(f);
    }
    let ids = &doc.boards.iter().find(|b| b.id == cfg.board_id)?.part_ids;
    let mut first = None;
    for p in doc.parts.iter().filter(|p| ids.contains(&p.id)) {
        let d = doc.definitions.iter().find(|x| x.id == p.definition_id)?;
        if !prof::is_switch_position(p, d) {
            continue;
        }
        let fam = d
            .mechanical_profile
            .as_ref()
            .and_then(|x| x.switch_family)
            .or_else(|| prof::inferred_switch_family(p, d))?;
        let cur = prof::switch_mounting_datum(fam);
        if first.is_some_and(|(_, x)| x != cur) {
            return None;
        }
        first.get_or_insert((fam, cur));
    }
    first.map(|(f, _)| f)
}

/// Run Douglas-Peucker from the caller's furthest vertex back to itself.
/// Keep the closing vertex for travel paths. Preview contours close implicitly.
/// The distance and threshold must use the same units (squared for travel),
/// so only points within the caller's Hausdorff bound are dropped.
pub(crate) fn simplify_closed_ring<T: Copy, D: Fn(T) -> f64>(
    ring: &[T],
    split: usize,
    threshold: f64,
    chord_distance: impl Fn(T, T) -> D,
) -> Vec<T> {
    let mut chain = Vec::with_capacity(ring.len() + 1);
    chain.extend_from_slice(&ring[split..]);
    chain.extend_from_slice(&ring[..=split]);
    let last = chain.len() - 1;
    let mut keep = vec![false; chain.len()];
    keep[0] = true;
    keep[last] = true;
    let mut stack = vec![(0, last)];
    while let Some((lo, hi)) = stack.pop() {
        let distance = chord_distance(chain[lo], chain[hi]);
        let (mut furthest, mut bound) = (lo, threshold);
        for (i, &point) in chain.iter().enumerate().take(hi).skip(lo + 1) {
            let d = distance(point);
            if d > bound {
                (furthest, bound) = (i, d);
            }
        }
        if furthest != lo {
            keep[furthest] = true;
            stack.extend([(lo, furthest), (furthest, hi)]);
        }
    }
    chain
        .into_iter()
        .zip(keep)
        .filter_map(|(point, kept)| kept.then_some(point))
        .collect()
}

/// Ephemeral bounded Douglas-Peucker simplification for preview XY-offset runs (`> 256` vertices).
pub(crate) fn simplify_contours_if_dense(cs: &[m::Contour], eps: f64) -> Cow<'_, [m::Contour]> {
    if !eps.is_finite() || eps <= 0.0 || !cs.iter().any(|c| c.points.len() > 256) {
        return Cow::Borrowed(cs);
    }
    let (mut out, mut changed) = (cs.to_vec(), false);
    for c in out.iter_mut().filter(|c| c.points.len() > 256) {
        let r = &c.points;
        let sp = (1..r.len())
            .max_by(|&i, &j| distance(r[0], r[i]).total_cmp(&distance(r[0], r[j])))
            .unwrap_or(0);
        if distance(r[0], r[sp]) <= 0.0 {
            continue;
        }
        let mut pts =
            simplify_closed_ring(r, sp, eps, |a, b| move |p| point_segment_distance(p, a, b));
        pts.pop();
        if pts.len() >= 3 && pts.len() < r.len() && crate::case::valid_opening_polygon(&pts) {
            (c.points, changed) = (pts, true);
        }
    }
    if changed {
        Cow::Owned(out)
    } else {
        Cow::Borrowed(cs)
    }
}

#[cfg(test)]
mod tests {
    use super::{MechanicalPreviewPatch as P, *};
    use crate::{mechanical::ClosureProposalCache, resolve::resolve_accepted, test_support::*};

    fn fixture(two_piece: bool) -> (m::ProjectDoc, Vec<m::BoardContours>) {
        let mut doc = switch_document(Vec::new(), Vec::new());
        let mut cfg = configuration("board");
        cfg.method = m::PlateMethod::Cnc;
        if two_piece {
            cfg.architecture = m::EnclosureArchitecture::TwoPiece {
                spec: m::TwoPieceSpec {
                    bezel_top_height: 8.0,
                    bezel_margin: 2.0,
                    bezel_overhang: 1.5,
                    parting_seam_z: None,
                    lip: None,
                    blocker: None,
                    overlap: None,
                },
            };
        }
        cfg.exterior_profile = m::ExteriorProfileSpec {
            typing_angle_deg: 5.0,
            front_chin_height_mm: Some(12.0),
            top_chamfer_mm: 0.5,
            bottom_chamfer_mm: 0.5,
            ..Default::default()
        };
        let mut cell = battery();
        cell.at = m::Vec2 { x: 60.0, y: 30.0 };
        cell.cable_exit = m::Vec2 { x: 75.0, y: 30.0 };
        cell.recess_in_wedge = true;
        cell.follow_underside = true;
        cfg.battery = Some(cell);
        doc.mechanical = Some(cfg);
        (
            doc,
            vec![m::BoardContours {
                board_id: "board".into(),
                contours: vec![rectangle(0.0, 0.0, 120.0, 60.0)],
            }],
        )
    }

    fn ops<'a>(bodies: &'a [m::CaseIR], id: &str) -> &'a [m::BodyOp] {
        &bodies.iter().find(|ir| ir.body.id == id).unwrap().body.ops
    }

    type OverlapDimCase = (fn(f64) -> P, fn(&mut m::ShellOverlapSpec, f64), f64);
    type BadOverlapCase = (fn(f64) -> P, f64, &'static str);

    fn overlap_base() -> m::ShellOverlapSpec {
        m::ShellOverlapSpec {
            drop_mm: 4.0,
            skirt_thickness_mm: 2.0,
            radial_clearance_mm: 0.3,
            edge_clearance_mm: 0.5,
            seam_gasket: Some(m::SeamGasketSpec {
                thickness_mm: 0.8,
                width_mm: 1.0,
            }),
        }
    }

    fn set_overlap(doc: &mut m::ProjectDoc, overlap: Option<m::ShellOverlapSpec>) {
        let cfg = doc.mechanical.as_mut().unwrap();
        match &mut cfg.architecture {
            m::EnclosureArchitecture::TwoPiece { spec } => spec.overlap = overlap,
            m::EnclosureArchitecture::Gasket {
                two_piece: Some(spec),
                ..
            } => spec.overlap = overlap,
            other => panic!("expected a two-piece or gasket architecture, got {other:?}"),
        }
    }

    fn gasket_overlap_doc() -> (m::ProjectDoc, Vec<m::BoardContours>) {
        let (mut doc, contours) = rectangle_gasket_fixture();
        doc.mechanical.as_mut().unwrap().architecture = m::EnclosureArchitecture::Gasket {
            style: m::GasketStyle::PoronStrip,
            carrier: m::GasketCarrier::Plate,
            plate_mode: m::PlateMode::Plated,
            compression: m::GasketCompressionSpec::poron_default(),
            closure: m::CaseClosureSpec::default_screws(),
            tuning: m::GasketTuningSpec::default(),
            pad: m::GasketPadSpec::default(),
            two_piece: Some(m::TwoPieceSpec {
                bezel_top_height: 8.5,
                bezel_margin: 2.0,
                bezel_overhang: 0.0,
                parting_seam_z: Some(5.0),
                lip: None,
                blocker: None,
                overlap: Some(overlap_base()),
            }),
        };
        let board_id = doc.mechanical.as_ref().unwrap().board_id.clone();
        (doc, vec![m::BoardContours { board_id, contours }])
    }

    #[test]
    fn preview_patches_noop_rejects_and_simplifies() {
        let (doc, bc) = fixture(false);
        let (target, opts) = (
            MechanicalTarget::Board {
                board_id: "board".into(),
            },
            PreviewCompileOptions::default(),
        );
        let run = |d, c, p, o| resolve_preview_bodies(d, c, &target, &p, &o);
        let (acc, _) = resolve_accepted(
            &doc,
            &bc[0].contours,
            None,
            &mut ClosureProposalCache::default(),
        );
        let cfg = doc.mechanical.as_ref().unwrap();
        let base = run(&doc, &bc, P::WallThickness(cfg.wall_thickness), opts).unwrap();
        assert_eq!(
            (base.battery, base.battery_pose, base.stack, base.blocked),
            (
                acc.battery,
                acc.battery_pose,
                acc.stack,
                acc.generation_blocked
            )
        );
        for (a, e) in base.bodies.iter().zip(&acc.case.bodies) {
            assert_eq!((&a.body.id, &a.body.ops), (&e.body.id, &e.body.ops));
        }
        for (p, id) in [
            (P::WallThickness(cfg.wall_thickness + 1.5), "bottom"),
            (P::BottomThickness(cfg.bottom_thickness + 1.5), "bottom"),
            (P::Clearance(cfg.clearance + 0.8), "bottom"),
            (P::PlateThickness(cfg.plate_thickness + 0.5), "plate"),
            (P::TypingAngleDeg(9.0), "bottom"),
            (P::TentingAngleDeg(4.0), "bottom"),
            (P::FrontChinHeightMm(Some(16.0)), "bottom"),
            (P::BottomChamferMm(1.2), "bottom"),
            (P::TrayRimHeightMm(Some(14.0)), "bottom"),
            (P::BatteryAngleDeg(90.0), "bottom"),
        ] {
            assert_ne!(
                ops(&base.bodies, id),
                ops(&run(&doc, &bc, p, opts).unwrap().bodies, id)
            );
        }
        let (tp_doc, tp_bc) = fixture(true);
        let base_tp = run(&tp_doc, &tp_bc, P::TopChamferMm(0.5), opts).unwrap();
        for p in [P::TopChamferMm(1.25), P::BezelTopHeightMm(13.0)] {
            assert_ne!(
                ops(&base_tp.bodies, "top-case"),
                ops(&run(&tp_doc, &tp_bc, p, opts).unwrap().bodies, "top-case")
            );
        }
        for bad in [
            P::WallThickness(0.0),
            P::BottomThickness(-1.0),
            P::Clearance(-0.1),
            P::PlateThickness(f64::INFINITY),
            P::TypingAngleDeg(15.5),
            P::TentingAngleDeg(21.0),
            P::FrontChinHeightMm(Some(0.0)),
            P::TopChamferMm(-0.1),
            P::BottomChamferMm(f64::NAN),
            P::TrayRimHeightMm(Some(0.0)),
            P::BatteryAngleDeg(361.0),
            P::BezelTopHeightMm(8.0),
        ] {
            assert!(run(&doc, &bc, bad, opts).is_err());
        }
        assert!(run(&tp_doc, &tp_bc, P::TrayRimHeightMm(Some(9.0)), opts).is_err());

        let n = 600usize;
        let pts = (0..n)
            .map(|i| {
                let t = i as f64 / n as f64 * std::f64::consts::TAU;
                m::Vec2 {
                    x: 60.0 + 50.0 * t.cos(),
                    y: 30.0 + 25.0 * t.sin(),
                }
            })
            .collect();
        let dense = vec![m::Contour {
            hole: false,
            points: pts,
        }];
        assert!(simplify_contours_if_dense(&dense, 0.05)[0].points.len() < n);
        let (d_bc, d_opts) = (
            vec![m::BoardContours {
                board_id: "board".into(),
                contours: dense,
            }],
            PreviewCompileOptions {
                xy_outline_simplify_mm: 0.05,
            },
        );
        let bot_n = |p| {
            run(&doc, &d_bc, p, d_opts)
                .unwrap()
                .bodies
                .into_iter()
                .find(|b| b.body.id == "bottom")
                .unwrap()
                .contours[0]
                .points
                .len()
        };
        assert!(bot_n(P::WallThickness(2.5)) < n && bot_n(P::TypingAngleDeg(6.0)) >= n);
    }

    #[test]
    fn preview_sandwich_upper_bezel_moves_only_the_stack_top() {
        let (mut doc, bc) = fixture(false);
        let cfg = doc.mechanical.as_mut().unwrap();
        cfg.architecture = m::EnclosureArchitecture::Sandwich {
            layers: framed_sandwich_layers(),
        };
        // The bezel slider test needs no battery; the fixture cell would sit
        // below the sandwich base and block the preview. Flat underside too:
        // tilt sculpting anchors the wedge clip to stack geometry, which the
        // bezel legitimately moves.
        cfg.battery = None;
        cfg.exterior_profile = m::ExteriorProfileSpec::default();
        let (target, opts) = (
            MechanicalTarget::Board {
                board_id: "board".into(),
            },
            PreviewCompileOptions::default(),
        );
        let run = |d, c, p| resolve_preview_bodies(d, c, &target, &p, &opts);
        let base = run(&doc, &bc, P::SandwichUpperBezelThicknessMm(3.0)).unwrap();
        assert!(!base.blocked, "{:?}", base.summary_diagnostic);
        let raised = run(&doc, &bc, P::SandwichUpperBezelThicknessMm(5.0)).unwrap();
        assert!(!raised.blocked, "{:?}", raised.summary_diagnostic);
        // Only the bezel stack entry moves; PCB/plate/bottom entries are identical.
        assert_eq!(base.stack.len(), raised.stack.len());
        for (before, after) in base.stack.iter().zip(&raised.stack) {
            if before.id == "layer:bezel" {
                assert_eq!((before.thickness, after.thickness), (3.0, 5.0));
                assert!((after.z - before.z).abs() < 1e-9);
            } else {
                assert_eq!((before.z, before.thickness), (after.z, after.thickness));
            }
        }
        // Only the bezel body rebuilds; the bottom skeleton is untouched.
        assert_eq!(ops(&base.bodies, "bottom"), ops(&raised.bodies, "bottom"));
        assert_ne!(
            ops(&base.bodies, "layer:bezel"),
            ops(&raised.bodies, "layer:bezel")
        );
        // Rejects non-Sandwich architectures and non-positive thickness.
        let (rigid, _) = fixture(false);
        assert!(run(&rigid, &bc, P::SandwichUpperBezelThicknessMm(3.0)).is_err());
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(
                run(&doc, &bc, P::SandwichUpperBezelThicknessMm(bad)).is_err(),
                "thickness {bad} must be rejected"
            );
        }
    }

    /// Every overlap dimension previews exactly what committing the same value
    /// builds, on both the rigid two-piece and gasket shell paths, and leaves
    /// the accepted document untouched (scrub cancellation drops the frame).
    #[test]
    fn preview_overlap_dimensions_match_committed_two_piece_and_gasket() {
        let dims: [OverlapDimCase; 6] = [
            (P::OverlapDropMm, |s, v| s.drop_mm = v, 6.0),
            (
                P::OverlapSkirtThicknessMm,
                |s, v| s.skirt_thickness_mm = v,
                2.5,
            ),
            (
                P::OverlapRadialClearanceMm,
                |s, v| s.radial_clearance_mm = v,
                0.5,
            ),
            (
                P::OverlapEdgeClearanceMm,
                |s, v| s.edge_clearance_mm = v,
                0.8,
            ),
            (
                P::OverlapSeamGasketThicknessMm,
                |s, v| s.seam_gasket.as_mut().unwrap().thickness_mm = v,
                1.1,
            ),
            (
                P::OverlapSeamGasketWidthMm,
                |s, v| s.seam_gasket.as_mut().unwrap().width_mm = v,
                1.4,
            ),
        ];
        let (mut doc, bc) = fixture(true);
        set_overlap(&mut doc, Some(overlap_base()));
        let (target, opts) = (
            MechanicalTarget::Board {
                board_id: "board".into(),
            },
            PreviewCompileOptions::default(),
        );
        let run = |d, c, p| resolve_preview_bodies(d, c, &target, &p, &opts);
        let frozen = doc.clone();
        let (acc, _) = resolve_accepted(
            &doc,
            &bc[0].contours,
            None,
            &mut ClosureProposalCache::default(),
        );
        assert!(
            !acc.generation_blocked,
            "overlap base must resolve: {:?}",
            acc.diagnostics
        );
        // A no-op preview reproduces the accepted bodies exactly.
        let base = run(&doc, &bc, P::OverlapDropMm(4.0)).unwrap();
        assert!(!base.blocked, "{:?}", base.summary_diagnostic);
        assert_eq!(base.bodies.len(), acc.case.bodies.len());
        for (got, want) in base.bodies.iter().zip(&acc.case.bodies) {
            assert_eq!(
                (&got.body.id, &got.body.ops),
                (&want.body.id, &want.body.ops)
            );
        }
        for &(patch_of, apply, value) in &dims {
            let preview = run(&doc, &bc, patch_of(value)).unwrap();
            assert!(!preview.blocked, "{:?}", preview.summary_diagnostic);
            let mut committed = doc.clone();
            let cfg = committed.mechanical.as_mut().unwrap();
            let m::EnclosureArchitecture::TwoPiece { spec } = &mut cfg.architecture else {
                panic!("two-piece fixture keeps its architecture");
            };
            apply(spec.overlap.as_mut().unwrap(), value);
            let (want, _) = resolve_accepted(
                &committed,
                &bc[0].contours,
                None,
                &mut ClosureProposalCache::default(),
            );
            assert!(
                !want.generation_blocked,
                "committed overlap must resolve: {:?}",
                want.diagnostics
            );
            assert_eq!(preview.bodies.len(), want.case.bodies.len());
            for (got, want) in preview.bodies.iter().zip(&want.case.bodies) {
                assert_eq!(
                    (&got.body.id, &got.body.ops),
                    (&want.body.id, &want.body.ops)
                );
            }
            assert!(
                preview
                    .bodies
                    .iter()
                    .zip(&base.bodies)
                    .any(|(got, rest)| got.body.ops != rest.body.ops),
                "value {value} must move at least one body"
            );
        }
        assert_eq!(doc, frozen, "preview must not mutate the accepted document");
        // Gasket shells carrying a two-piece spec preview the same fields; one
        // skirt dimension plus one seal dimension cover both mutators.
        let (gasket, gbc) = gasket_overlap_doc();
        let gasket_target = MechanicalTarget::Board {
            board_id: gbc[0].board_id.clone(),
        };
        let grun = |d, c, p| resolve_preview_bodies(d, c, &gasket_target, &p, &opts);
        let gasket_dims: [OverlapDimCase; 2] = [
            (P::OverlapDropMm, dims[0].1, 6.0),
            (P::OverlapSeamGasketWidthMm, dims[5].1, 1.4),
        ];
        for (patch_of, apply, value) in gasket_dims {
            let preview = grun(&gasket, &gbc, patch_of(value)).unwrap();
            assert!(!preview.blocked, "{:?}", preview.summary_diagnostic);
            let mut committed = gasket.clone();
            set_overlap_commit(&mut committed, |spec| apply(spec, value));
            let (want, _) = resolve_accepted(
                &committed,
                &gbc[0].contours,
                None,
                &mut ClosureProposalCache::default(),
            );
            assert!(
                !want.generation_blocked,
                "committed gasket overlap must resolve: {:?}",
                want.diagnostics
            );
            assert_eq!(preview.bodies.len(), want.case.bodies.len());
            for (got, want) in preview.bodies.iter().zip(&want.case.bodies) {
                assert_eq!(
                    (&got.body.id, &want.body.ops),
                    (&want.body.id, &want.body.ops)
                );
            }
        }
    }

    fn set_overlap_commit(doc: &mut m::ProjectDoc, apply: impl FnOnce(&mut m::ShellOverlapSpec)) {
        let cfg = doc.mechanical.as_mut().unwrap();
        let m::EnclosureArchitecture::Gasket {
            two_piece: Some(spec),
            ..
        } = &mut cfg.architecture
        else {
            panic!("gasket fixture keeps its two-piece spec");
        };
        apply(spec.overlap.as_mut().unwrap());
    }

    #[test]
    fn preview_overlap_rejects_flush_wrong_arch_missing_gasket_and_invalid() {
        let (mut overlapping, bc) = fixture(true);
        set_overlap(&mut overlapping, Some(overlap_base()));
        let (mut flush, _) = fixture(true);
        set_overlap(&mut flush, None);
        let (tray, _) = fixture(false);
        let (mut gasket_bare, gbc) = gasket_overlap_doc();
        set_overlap(
            &mut gasket_bare,
            Some(m::ShellOverlapSpec {
                seam_gasket: None,
                ..overlap_base()
            }),
        );
        let (mut gasket_plain, _) = gasket_overlap_doc();
        gasket_plain.mechanical.as_mut().unwrap().architecture = m::EnclosureArchitecture::Gasket {
            style: m::GasketStyle::PoronStrip,
            carrier: m::GasketCarrier::Plate,
            plate_mode: m::PlateMode::Plated,
            compression: m::GasketCompressionSpec::poron_default(),
            closure: m::CaseClosureSpec::default_screws(),
            tuning: m::GasketTuningSpec::default(),
            pad: m::GasketPadSpec::default(),
            two_piece: None,
        };
        let (target, gasket_target, opts) = (
            MechanicalTarget::Board {
                board_id: "board".into(),
            },
            MechanicalTarget::Board {
                board_id: gbc[0].board_id.clone(),
            },
            PreviewCompileOptions::default(),
        );
        // Flush joints, non-two-piece architectures, and gaskets without a
        // two-piece spec reject every overlap dimension.
        for patch in [
            P::OverlapDropMm(6.0),
            P::OverlapSkirtThicknessMm(2.5),
            P::OverlapRadialClearanceMm(0.5),
            P::OverlapEdgeClearanceMm(0.8),
            P::OverlapSeamGasketThicknessMm(1.1),
            P::OverlapSeamGasketWidthMm(1.4),
        ] {
            assert!(
                resolve_preview_bodies(&flush, &bc, &target, &patch, &opts).is_err(),
                "flush must reject {patch:?}"
            );
            assert!(
                resolve_preview_bodies(&tray, &bc, &target, &patch, &opts).is_err(),
                "tray must reject {patch:?}"
            );
            assert!(
                resolve_preview_bodies(&gasket_plain, &gbc, &gasket_target, &patch, &opts).is_err(),
                "gasket without two-piece must reject {patch:?}"
            );
        }
        // Seal dimensions reject an overlapping joint whose gasket is off, while
        // the skirt dimensions still preview there.
        for patch in [
            P::OverlapSeamGasketThicknessMm(1.1),
            P::OverlapSeamGasketWidthMm(1.4),
        ] {
            assert!(
                resolve_preview_bodies(&gasket_bare, &gbc, &gasket_target, &patch, &opts).is_err(),
                "missing gasket must reject {patch:?}"
            );
        }
        assert!(
            resolve_preview_bodies(
                &gasket_bare,
                &gbc,
                &gasket_target,
                &P::OverlapDropMm(6.0),
                &opts
            )
            .is_ok()
        );
        // Non-positive drops/skirts/seals and negative clearances reject, with
        // the committed validator's field labels.
        let bad: [BadOverlapCase; 13] = [
            (P::OverlapDropMm, 0.0, "Overlap drop"),
            (P::OverlapDropMm, -1.0, "Overlap drop"),
            (P::OverlapDropMm, f64::NAN, "Overlap drop"),
            (P::OverlapSkirtThicknessMm, 0.0, "Overlap skirt thickness"),
            (
                P::OverlapSkirtThicknessMm,
                f64::NAN,
                "Overlap skirt thickness",
            ),
            (
                P::OverlapRadialClearanceMm,
                -0.1,
                "Overlap radial clearance",
            ),
            (
                P::OverlapRadialClearanceMm,
                f64::NAN,
                "Overlap radial clearance",
            ),
            (P::OverlapEdgeClearanceMm, -0.5, "Overlap edge clearance"),
            (
                P::OverlapEdgeClearanceMm,
                f64::INFINITY,
                "Overlap edge clearance",
            ),
            (
                P::OverlapSeamGasketThicknessMm,
                0.0,
                "Seam gasket thickness",
            ),
            (
                P::OverlapSeamGasketThicknessMm,
                f64::NAN,
                "Seam gasket thickness",
            ),
            (P::OverlapSeamGasketWidthMm, -1.0, "Seam gasket width"),
            (
                P::OverlapSeamGasketWidthMm,
                f64::INFINITY,
                "Seam gasket width",
            ),
        ];
        for (patch_of, value, label) in bad {
            let err = resolve_preview_bodies(&overlapping, &bc, &target, &patch_of(value), &opts)
                .expect_err("invalid value must reject");
            assert!(err.contains(label), "error {err:?} must name {label}");
        }
    }
}
