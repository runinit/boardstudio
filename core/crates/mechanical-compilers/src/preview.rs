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
    }
    match patch {
        TypingAngleDeg(_) | TentingAngleDeg(_) | FrontChinHeightMm(_) | TopChamferMm(_)
        | BottomChamferMm(_) => cfg.exterior_profile.validate()?,
        BezelTopHeightMm(_) | TrayRimHeightMm(_) | SandwichUpperBezelThicknessMm(_) => {
            cfg.architecture.validate()?
        }
        _ => {}
    }
    eff.mechanical = Some(cfg);
    let xy = matches!(patch, WallThickness(_) | Clearance(_));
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
        let mut chain = r[sp..].to_vec();
        chain.extend_from_slice(&r[..=sp]);
        let (mut keep, mut stack) = (vec![false; chain.len()], vec![(0, chain.len() - 1)]);
        keep[0] = true;
        while let Some((lo, hi)) = stack.pop() {
            let (mut bi, mut bd) = (0, eps);
            for i in lo + 1..hi {
                let d = point_segment_distance(chain[i], chain[lo], chain[hi]);
                if d > bd {
                    (bi, bd) = (i, d);
                }
            }
            if bi > 0 {
                keep[bi] = true;
                stack.extend([(lo, bi), (bi, hi)]);
            }
        }
        let pts: Vec<_> = (0..chain.len())
            .filter_map(|i| keep[i].then_some(chain[i]))
            .collect();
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
}
