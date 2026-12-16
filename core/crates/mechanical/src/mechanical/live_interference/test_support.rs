//! Shared live-interference fixtures built on [`crate::test_support`].

use super::super::placement_draft::{
    MirrorPartner, PlacementCandidate, PlacementDraft, PlacementEvaluator, PlacementItem,
};
use super::super::{LiveClearanceSnapshot, MechanicalInputs, build_live_snapshot};
use crate::geometry2d::{add, points_bounds};
use crate::mechanical::battery_search::{BatteryReferencePose, BatterySearchOptions};
use crate::mechanical::edit::{MechanicalIdentityLedger, apply_batch_with_ledger};
use crate::mechanical::features;
use crate::mechanical::keepouts::{Keepout, KeepoutKind};
use crate::model::*;
use crate::test_support::{
    edit_configuration, generator_definition, hardware, mirror_pair, pose, rectangle,
    rigid_configuration, switch_document, switch_part,
};
use boardstudio_model::mechanical::change::{MechanicalEdit, MechanicalTarget, MountCollection};
use serde_json::json;

pub fn v(x: f64, y: f64) -> Vec2 {
    Vec2 { x, y }
}

pub fn keepout(owner: &str, kind: KeepoutKind, points: Vec<Vec2>, z: (f64, f64)) -> Keepout {
    Keepout {
        bounds: points_bounds(&points),
        owner: owner.into(),
        kind,
        purpose: kind.default_purpose(),
        points,
        circle: None,
        z_range: z,
        courtyard_only: false,
    }
}

pub fn support_with_anchor(id: &str, at: Vec2, anchor: f64) -> MechanicalGasketSupport {
    MechanicalGasketSupport {
        fit_error: None,
        placement: None,
        id: id.into(),
        region_id: "r".into(),
        outline_key: "k".into(),
        anchor,
        at,
        tangent: v(1.0, 0.0),
        normal: v(0.0, 1.0),
        length: 10.0,
        width: 3.0,
        z: 1.8,
        thickness: 1.7,
        pair_id: None,
        mirror_axis: None,
        unlinked: false,
    }
}

pub fn support(id: &str, at: Vec2) -> MechanicalGasketSupport {
    support_with_anchor(id, at, 0.0)
}

pub fn inputs_for(document: &ProjectDoc, contours: &[Contour]) -> MechanicalInputs {
    let config = document
        .mechanical
        .as_ref()
        .expect("authored configuration");
    MechanicalInputs {
        board_id: config.board_id.clone(),
        configuration: config.clone(),
        automatic: false,
        parts: document.parts.clone(),
        board_contours: contours.to_vec(),
        findings: Vec::new(),
        gasket_supports: Vec::new(),
        magnetic_rails: Vec::new(),
    }
}

pub fn snapshot_for(
    document: &ProjectDoc,
    contours: &[Contour],
    assembly: &MechanicalAssembly,
) -> LiveClearanceSnapshot {
    build_live_snapshot(document, &inputs_for(document, contours), assembly)
}

pub fn base_snapshot() -> LiveClearanceSnapshot {
    LiveClearanceSnapshot {
        base_rings: vec![rectangle(0.0, 0.0, 100.0, 60.0)],
        outer: vec![rectangle(0.0, 0.0, 100.0, 60.0)],
        clearance: 0.5,
        minimum_wall: 2.05,
        settings_tolerance: 0.05,
        pcb_bottom: -1.6,
        plate_bottom: 3.5,
        suspension_top: 3.5,
        stack_range: (-6.0, 6.5),
        ..LiveClearanceSnapshot::default()
    }
}

/// PCB 10..90 x 10..50 inside a 0..100 x 0..60 case.
pub fn placement_snapshot() -> LiveClearanceSnapshot {
    LiveClearanceSnapshot {
        base_rings: vec![rectangle(10.0, 10.0, 90.0, 50.0)],
        gasket_upper_z: Some((3.5, 5.0)),
        ..base_snapshot()
    }
}

pub fn mount(id: &str, at: Vec2, hole: f64, boss: f64, height: Option<f64>) -> Mount {
    Mount {
        id: id.into(),
        at,
        kind: MountKind::Boss,
        hole_diameter: hole,
        boss_diameter: Some(boss),
        height,
    }
}

pub fn boss(id: &str, at: Vec2, boss_diameter: f64) -> Mount {
    mount(id, at, 2.2, boss_diameter, None)
}

pub fn closure(id: &str, at: Vec2) -> PlacementItem {
    closure_mount(mount(id, at, 2.2, 4.0, None))
}

pub fn closure_mount(mount: Mount) -> PlacementItem {
    PlacementItem::Mount {
        mount,
        collection: MountCollection::Closure,
    }
}

pub fn plain_hole(id: &str, at: Vec2) -> PlacementItem {
    PlacementItem::Mount {
        mount: Mount {
            kind: MountKind::Hole,
            boss_diameter: None,
            ..mount(id, at, 2.2, 0.0, None)
        },
        collection: MountCollection::Suspension,
    }
}

pub fn suspension(id: &str, at: Vec2) -> PlacementItem {
    PlacementItem::Mount {
        mount: mount(id, at, 2.2, 4.0, None),
        collection: MountCollection::Suspension,
    }
}

pub fn evaluator(snapshot: LiveClearanceSnapshot, document: &ProjectDoc) -> PlacementEvaluator {
    PlacementEvaluator::from_snapshot(snapshot, document, &edit_configuration())
}

pub fn empty_document() -> ProjectDoc {
    switch_document(vec![], vec![])
}

pub fn draft(items: impl IntoIterator<Item = (PlacementItem, bool)>) -> PlacementDraft {
    PlacementDraft::from_candidates(
        items
            .into_iter()
            .map(|(item, pinned)| PlacementCandidate { item, pinned })
            .collect(),
    )
}

pub fn cell(at: Vec2, cable_exit: Vec2) -> MechanicalBattery {
    MechanicalBattery {
        cable_width: None,
        size: Vec3 {
            x: 30.0,
            y: 12.0,
            z: 3.0,
        },
        at,
        cable_exit,
        angle_deg: 0.0,
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
    }
}

pub fn battery_cell(
    at: Vec2,
    cable_exit: Vec2,
    size: Vec3,
    angle_deg: f64,
    recess_in_wedge: bool,
    follow_underside: bool,
) -> MechanicalBattery {
    MechanicalBattery {
        cable_width: Some(2.0),
        size,
        at,
        cable_exit,
        angle_deg,
        recess_in_wedge,
        follow_underside,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
    }
}

pub fn battery_24x12(at: Vec2, cable_exit: Vec2) -> MechanicalBattery {
    battery_cell(
        at,
        cable_exit,
        Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        0.0,
        false,
        false,
    )
}

pub fn switch_mx_doc(parts: Vec<Part>) -> ProjectDoc {
    switch_document(
        parts,
        vec![generator_definition(
            "sw-def",
            "ceoloide/switch_mx",
            json!({}),
        )],
    )
}

pub fn switch_under_doc(config: MechanicalConfiguration) -> ProjectDoc {
    let mut sw9 = switch_part("sw9", "sw-def", Some(json!({ "hotswap": true })));
    sw9.pose.at = v(80.0, 35.0);
    let mut sw10 = switch_part("sw10", "sw-def", Some(json!({ "hotswap": false })));
    sw10.pose.at = v(110.0, 35.0);
    let mut doc = switch_mx_doc(vec![sw9, sw10]);
    doc.mechanical = Some(config);
    doc
}

/// The fixture's authored gasket tuning and pad settings. Tests that replace
/// the fixture architecture must carry these over: before the v10 cutover they
/// lived on `config.internal_gasket` / `config.gasket_layout` and survived an
/// architecture override, so resetting them changes the support layout.
pub fn fixture_gasket_layout(
    config: &MechanicalConfiguration,
) -> (GasketTuningSpec, GasketPadSpec) {
    match &config.architecture {
        EnclosureArchitecture::Gasket { tuning, pad, .. } => (tuning.clone(), pad.clone()),
        _ => (GasketTuningSpec::default(), GasketPadSpec::default()),
    }
}

pub fn apply_edits(
    document: &mut ProjectDoc,
    contours: &[Contour],
    edits: &[MechanicalEdit],
) -> Result<Vec<String>, String> {
    let board_contours = [BoardContours {
        board_id: document.boards[0].id.clone(),
        contours: contours.to_vec(),
    }];
    apply_batch_with_ledger(
        document,
        &board_contours,
        edits,
        &MechanicalIdentityLedger::default(),
    )
}

pub fn board_target() -> MechanicalTarget {
    MechanicalTarget::Board {
        board_id: "board".into(),
    }
}

pub fn gasket_with(closure: CaseClosureSpec) -> EnclosureArchitecture {
    let mut architecture = EnclosureArchitecture::plate_tab_gasket_default();
    if let EnclosureArchitecture::Gasket { closure: spec, .. } = &mut architecture {
        *spec = closure;
    }
    architecture
}

pub fn rail_spec(profile: MagneticRailProfile) -> CaseClosureSpec {
    CaseClosureSpec::MagneticRails {
        strip_width_mm: 3.0,
        strip_depth_mm: 2.1,
        recess_clearance_mm: 0.1,
        min_wall_mm: 1.0,
        min_segment_length_mm: 15.0,
        step_height_mm: 3.0,
        radial_clearance_mm: 0.2,
        profile,
    }
}

pub fn magnets_spec() -> CaseClosureSpec {
    CaseClosureSpec::Magnets {
        diameter_mm: 3.0,
        depth_mm: 2.1,
        step_height_mm: 3.0,
        radial_clearance_mm: 0.2,
        min_per_half: 2,
    }
}

pub fn test_rail(id: &str, at: Vec2, profile: MagneticRailProfile) -> PlacementItem {
    let channel_center = add(at, v(0.0, 3.6));
    PlacementItem::MagneticRail {
        rail: ResolvedMagneticRail {
            id: id.into(),
            region_id: "r".into(),
            outline_key: "k".into(),
            anchor: 0.25,
            at,
            channel_center,
            tangent: v(1.0, 0.0),
            normal: v(0.0, 1.0),
            length: 20.0,
            channel_width: 3.2,
            pocket_depth: 2.0,
            land_width: 5.2,
            lower_z_band: (-1.0, 1.0),
            upper_z_band: (1.0, 3.0),
            profile,
            disc_centers: if matches!(profile, MagneticRailProfile::DiscArray { .. }) {
                [-5.0, 0.0, 5.0]
                    .map(|x| add(channel_center, v(x, 0.0)))
                    .to_vec()
            } else {
                vec![]
            },
            placement: Some(GasketPlacement::Generated),
            pair_id: None,
            mirror_axis: None,
            unlinked: false,
            fit_error: None,
        },
    }
}

pub fn valid_pair_hardware(
    left_cfg: &MechanicalConfiguration,
    right_cfg: &MechanicalConfiguration,
    mapping: Pose2,
    features: Vec<MechanicalFeature>,
) -> HardwareConfiguration {
    let left = PhysicalBoardInstance {
        id: "left".into(),
        name: "Left".into(),
        board_id: left_cfg.board_id.clone(),
        half: "left".into(),
        role: String::new(),
        flipped: false,
        controller_part_id: None,
        mechanical: Some(left_cfg.clone()),
        mechanical_disabled: false,
        construction_ownership: MechanicalConstructionOwnership::Pair,
        mechanical_identity_reservation: None,
    };
    let right = PhysicalBoardInstance {
        id: "right".into(),
        name: "Right".into(),
        board_id: right_cfg.board_id.clone(),
        half: "right".into(),
        role: String::new(),
        flipped: true,
        controller_part_id: None,
        mechanical: Some(right_cfg.clone()),
        mechanical_disabled: false,
        construction_ownership: MechanicalConstructionOwnership::Pair,
        mechanical_identity_reservation: None,
    };
    let mut hw = hardware(vec![left, right], HardwareTransport::None);
    hw.pairs.push(mirror_pair(
        "pair",
        ["left", "right"],
        mapping,
        SharedEnclosureSpec::from_configuration(left_cfg),
        features,
    ));
    hw
}

pub fn split_pair_rigid_fixture(
    left_bat: MechanicalBattery,
    right_bat: MechanicalBattery,
    wall_thickness: f64,
    extra_left_mounts: Vec<Mount>,
    features: Vec<MechanicalFeature>,
) -> (ProjectDoc, Vec<BoardContours>) {
    let board_contours = vec![BoardContours {
        board_id: "board".into(),
        contours: vec![rectangle(-70.0, -35.0, 70.0, 35.0)],
    }];
    let mut left_cfg = rigid_configuration("board");
    left_cfg.wall_thickness = wall_thickness;
    left_cfg.mounts = extra_left_mounts;
    left_cfg.closure_mounts = None;
    left_cfg.battery = Some(left_bat);
    let mut right_cfg = left_cfg.clone();
    right_cfg.mounts = Vec::new();
    right_cfg.battery = Some(right_bat);

    let mut sw9 = switch_part("sw9", "sw-def", Some(json!({ "hotswap": true })));
    sw9.pose.at = v(15.0, 0.0);
    let mut sw10 = switch_part("sw10", "sw-def", Some(json!({ "hotswap": false })));
    sw10.pose.at = v(15.0, 20.0);
    let mut doc = switch_mx_doc(vec![sw9, sw10]);
    doc.mechanical = Some(left_cfg.clone());
    doc.outline = vec![OutlineFeature::Rect {
        anchor_part_id: None,
        id: "outline-0".into(),
        center: v(0.0, 0.0),
        size: v(140.0, 70.0),
        radius: 0.0,
        rotation: None,
        operation: Operation::Add,
    }];
    doc.boards[0].outline_ids = vec!["outline-0".into()];

    doc.hardware = Some(valid_pair_hardware(
        &left_cfg,
        &right_cfg,
        pose(0.0, 0.0, 0.0),
        features,
    ));
    features::validate(&doc).expect("valid split rigid fixture");
    (doc, board_contours)
}

pub const SQUARE_BAR: MagneticRailProfile = MagneticRailProfile::Bar {
    end_cap: MagneticRailEndCap::Square,
};

pub fn right_partner(mapping: Pose2) -> MirrorPartner {
    MirrorPartner {
        instance_id: "right".into(),
        mapping,
        feature_links: Default::default(),
        local_only_features: Default::default(),
    }
}

pub fn first_rail(draft: &PlacementDraft) -> ResolvedMagneticRail {
    draft
        .candidates
        .iter()
        .find_map(|c| match &c.item {
            PlacementItem::MagneticRail { rail } => Some(rail.clone()),
            _ => None,
        })
        .expect("compiled rail")
}

pub fn pcb_magnet_gasket(compression: GasketCompressionSpec) -> EnclosureArchitecture {
    EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Pcb,
        plate_mode: PlateMode::Plated,
        compression,
        closure: CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 2.1,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.15,
            min_per_half: 4,
        },
        tuning: Default::default(),
        pad: Default::default(),
        two_piece: None,
    }
}

pub fn compiled_battery_band(assembly: &MechanicalAssembly) -> (f64, f64) {
    assembly
        .live_placement
        .as_ref()
        .unwrap()
        .datums
        .battery_z_band
        .unwrap()
}

pub fn locked_search(
    cell: &MechanicalBattery,
    exit_x: f64,
    clearance: f64,
) -> BatterySearchOptions {
    BatterySearchOptions {
        size: cell.size,
        cable_width: cell.cable_width,
        reference_pose: Some(BatteryReferencePose {
            at: cell.at,
            angle_deg: 0.0,
            cable_exit: cell.cable_exit,
        }),
        allowed_angles_deg: Some(vec![0.0]),
        locked_local_exit: Some(Vec2 { x: exit_x, y: 0.0 }),
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        search_margin_mm: clearance,
        preset: None,
        allow_dimension_swap: false,
    }
}
