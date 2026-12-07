use super::apply_unscripted;
use crate::*;

fn apply_create_mirrored_pair(
    doc: &mut ProjectDoc,
    left: &Layout,
    right: &Layout,
    matrix: &Matrix,
    definitions: &Option<Vec<PartDefinition>>,
) -> Result<Vec<String>, String> {
    let link = right
        .mirror_link
        .as_ref()
        .ok_or("A new mirrored pair must be linked")?;
    if left.mirror_link.is_some()
        || link.source_id != left.id
        || left.id == right.id
        || left.matrix_ids != [matrix.id.clone()]
        || right.matrix_ids.len() != 1
        || left.matrix_ids == right.matrix_ids
        || matrix.board_id.as_ref() != Some(&left.board_id)
        || left.board_id != right.board_id
        || !left.part_ids.is_empty()
        || !right.part_ids.is_empty()
        || !matrix.part_ids.is_empty()
        || doc
            .layouts
            .iter()
            .any(|layout| layout.id == left.id || layout.id == right.id)
        || doc
            .matrices
            .iter()
            .any(|item| left.matrix_ids.contains(&item.id) || right.matrix_ids.contains(&item.id))
    {
        return Err(
            "Mirrored pair requires two new layouts and distinct matrices on one board".into(),
        );
    }
    let mut changed = apply_unscripted(
        doc,
        &EditOperation::SetMatrix {
            matrix: matrix.clone(),
            definitions: definitions.clone(),
        },
    )?;
    let mut target = right.clone();
    target.mirror_link = None;
    target.matrix_ids.clear();
    doc.layouts.extend([left.clone(), target]);
    changed.extend(mirrored_half::create_pair(
        doc,
        mirrored_half::MirroredPair {
            id: right.id.clone(),
            source: mirrored_half::MirrorDestination::SameBoardLayout(left.id.clone()),
            destination: mirrored_half::MirrorDestination::SameBoardLayout(right.id.clone()),
            mapping: layout::axis_mapping(link.axis_x),
            overrides: vec![],
        },
    )?);
    Ok(changed)
}

fn feature_correspondences(
    configuration: &MechanicalConfiguration,
) -> Vec<crate::mechanical::change::MechanicalFeatureCorrespondence> {
    let same = |kind: MechanicalFeatureKind, id: &str| {
        crate::mechanical::change::MechanicalFeatureCorrespondence {
            kind,
            first_feature_id: id.into(),
            second_feature_id: id.into(),
            source_instance_id: None,
        }
    };
    configuration
        .mounts
        .iter()
        .map(|mount| same(MechanicalFeatureKind::Mount, &mount.id))
        .chain(
            configuration
                .closure_mounts
                .iter()
                .flatten()
                .map(|mount| same(MechanicalFeatureKind::ClosureMount, &mount.id)),
        )
        .chain(
            configuration
                .openings
                .iter()
                .flatten()
                .map(|opening| same(MechanicalFeatureKind::Opening, &opening.id)),
        )
        .chain(
            configuration
                .gasket_layout
                .iter()
                .flat_map(|layout| &layout.supports)
                .map(|support| same(MechanicalFeatureKind::GasketSupport, &support.id)),
        )
        .chain(
            configuration
                .magnetic_rails
                .iter()
                .flatten()
                .map(|rail| same(MechanicalFeatureKind::MagneticRail, &rail.id)),
        )
        .collect()
}

fn validate_mirrored_half_request(
    doc: &ProjectDoc,
    source_instance_id: &str,
    mode: &MirroredHalfMode,
    physical_setup: Option<&MirroredHalfPhysicalSetup>,
    companion: (MirroredCompanionMode, Option<MirroredCompanionTweak>),
    mapping: Pose2,
) -> Result<(), String> {
    let (companion_mode, companion_tweak) = companion;
    crate::mechanical::halves::validate_companion(companion_mode, companion_tweak)?;
    if !(mapping.at.x.is_finite() && mapping.at.y.is_finite() && mapping.rotation.is_finite()) {
        return Err("The mirrored half's mapping must be finite.".into());
    }
    if matches!(mode, MirroredHalfMode::ReuseBoard { .. }) {
        if companion_tweak.is_some() {
            return Err(
                "reuse-board copies no companions; companionTweak requires new-board".into(),
            );
        }
        if mapping.at.x != 0.0 || mapping.at.y != 0.0 || mapping.rotation != 0.0 {
            return Err(
                "A flipped instance of a reused board must use zero translation and zero rotation."
                    .into(),
            );
        }
    }
    if let Some(setup) = physical_setup {
        if setup.topology != HardwareTopology::Split
            || !matches!(
                setup.transport,
                HardwareTransport::Wired | HardwareTransport::Wireless
            )
        {
            return Err(
                "Mirrored physical setup requires split topology and wired or wireless transport."
                    .into(),
            );
        }
        let source = &setup.source_instance;
        if source.id != *source_instance_id
            || source.board_id != setup.shared_construction.board_id
            || !doc.boards.iter().any(|board| board.id == source.board_id)
        {
            return Err(
                "Physical setup source and shared construction must belong to a configured board."
                    .into(),
            );
        }
    }
    Ok(())
}

fn sync_mirrored_mechanical_pair(
    next: &mut ProjectDoc,
    board_contours: &[BoardContours],
    identities: &mechanical::edit::MechanicalIdentityLedger,
    pair: (
        &str,
        &str,
        &MirroredHalfMode,
        MirroredCompanionMode,
        Pose2,
        Option<&PartDefinition>,
    ),
    changed: &mut Vec<String>,
) -> Result<(), String> {
    let (pair_id, source_instance_id, mode, companion_mode, mapping, mounting_hole) = pair;
    let source_board_id = next
        .hardware
        .as_ref()
        .and_then(|h| h.instances.iter().find(|i| i.id == *source_instance_id))
        .map(|i| i.board_id.clone())
        .ok_or("Unknown source physical instance")?;
    let (mirror_instance_id, mirror_board_id, is_new_board) = match mode {
        MirroredHalfMode::NewBoard {
            board_id,
            instance_id,
        } => (instance_id.as_str(), board_id.clone(), true),
        MirroredHalfMode::ReuseBoard { instance_id } => {
            (instance_id.as_str(), source_board_id.clone(), false)
        }
    };
    let Ok(source_inputs) = crate::mechanical::inputs::effective_inputs(
        next,
        &[],
        &crate::mechanical::MechanicalTarget::Instance {
            instance_id: source_instance_id.to_owned(),
        },
    ) else {
        return Ok(());
    };
    if let Some(mirror_instance) = next
        .hardware
        .as_mut()
        .and_then(|h| h.instances.iter_mut().find(|i| i.id == mirror_instance_id))
        && mirror_instance.mechanical.is_none()
    {
        let mut cfg = source_inputs.configuration;
        cfg.board_id.clone_from(&mirror_board_id);
        if is_new_board {
            cfg.hardware = None;
            cfg.critical_fits = None;
            cfg.battery = None;
        }
        mirror_instance.mechanical = Some(cfg);
    }
    let mirror_inputs = crate::mechanical::inputs::effective_inputs(
        next,
        &[],
        &crate::mechanical::MechanicalTarget::Instance {
            instance_id: mirror_instance_id.to_owned(),
        },
    )?;
    let edit = crate::mechanical::MechanicalEdit {
        target: crate::mechanical::MechanicalTarget::Instance {
            instance_id: source_instance_id.to_owned(),
        },
        change: crate::mechanical::MechanicalChange::LinkMirrorPair {
            pair_id: pair_id.to_owned(),
            members: [source_instance_id.to_owned(), mirror_instance_id.to_owned()],
            mapping,
            construction_source: source_instance_id.to_owned(),
            correspondences: feature_correspondences(&mirror_inputs.configuration),
        },
        mounting_hole: mounting_hole.cloned().map(Box::new),
    };
    changed.extend(crate::mechanical::edit::apply_with_ledger(
        next,
        board_contours,
        &edit,
        identities,
    )?);
    if !is_new_board
        && let Some(pair) = next
            .hardware
            .as_mut()
            .and_then(|h| h.pairs.iter_mut().find(|p| p.id == *pair_id))
    {
        pair.halves = Some(MirroredHalves {
            companion_mode,
            source_board_id,
            mirror_board_id,
        });
    }
    Ok(())
}

fn apply_create_mirrored_half(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    op: &EditOperation,
    identities: &mechanical::edit::MechanicalIdentityLedger,
) -> Result<Vec<String>, String> {
    let EditOperation::CreateMirroredHalf {
        pair_id,
        source_instance_id,
        mode,
        labels,
        physical_setup,
        companion_mode,
        companion_tweak,
        mapping,
        mounting_hole,
        id_rule: MirroredIdRule::BoardPrefix,
    } = op
    else {
        unreachable!("apply_create_mirrored_half requires CreateMirroredHalf");
    };
    validate_mirrored_half_request(
        doc,
        source_instance_id,
        mode,
        physical_setup.as_ref(),
        (*companion_mode, *companion_tweak),
        *mapping,
    )?;
    let mut next = doc.clone();
    let mut changed = mirrored_half::create_half(
        &mut next,
        pair_id,
        source_instance_id,
        mode,
        labels.as_ref(),
        physical_setup.as_ref(),
        *mapping,
    )?;
    sync_mirrored_mechanical_pair(
        &mut next,
        board_contours,
        identities,
        (
            pair_id,
            source_instance_id,
            mode,
            *companion_mode,
            *mapping,
            mounting_hole.as_deref(),
        ),
        &mut changed,
    )?;
    layout::validate(&next)?;
    crate::mechanical::halves::validate_document(&next)?;
    changed.sort();
    changed.dedup();
    *doc = next;
    Ok(changed)
}

fn apply_set_layout(doc: &mut ProjectDoc, incoming: &Layout) -> Result<Vec<String>, String> {
    if incoming.mirror_link.is_some() {
        return Err("Layout mirror links are unsupported; use a mirrored pair".into());
    }
    let current = doc
        .layouts
        .iter_mut()
        .find(|layout| layout.id == incoming.id)
        .ok_or("Layout does not exist")?;
    if current.board_id != incoming.board_id || current.matrix_ids != incoming.matrix_ids {
        return Err("Layout ownership cannot be reassigned".into());
    }
    *current = incoming.clone();
    layout::validate(doc)?;
    Ok(std::iter::once(incoming.id.clone())
        .chain(incoming.matrix_ids.clone())
        .collect())
}

fn apply_set_companion_placement(
    doc: &mut ProjectDoc,
    pair_id: &str,
    targets: &[CompanionPlacementTarget],
    tweak: Option<&MirroredCompanionTweak>,
) -> Result<Vec<String>, String> {
    let mut changed = Vec::new();
    for target in targets {
        if let (CompanionPlacementTarget::Item { mirror_id, .. }, Some(tweak)) = (target, tweak) {
            changed.extend(mirrored_half::set_companion_pose(
                doc,
                pair_id,
                mirror_id,
                Pose2 {
                    at: Vec2 {
                        x: tweak.x,
                        y: tweak.y,
                    },
                    rotation: tweak.rotation,
                },
            )?);
        }
    }
    Ok(changed)
}

pub(super) fn try_apply(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    op: &EditOperation,
    identities: &mechanical::edit::MechanicalIdentityLedger,
) -> Option<Result<Vec<String>, String>> {
    Some(match op {
        EditOperation::CreateMirroredPair {
            left,
            right,
            matrix,
            definitions,
        } => apply_create_mirrored_pair(doc, left, right, matrix, definitions),
        EditOperation::CreateMirroredHalf { .. } => {
            apply_create_mirrored_half(doc, board_contours, op, identities)
        }
        EditOperation::SetLayout { layout: incoming } => apply_set_layout(doc, incoming),
        EditOperation::SetSplitGap { .. } => {
            Err("Layout mirror links are unsupported; use a mirrored pair".into())
        }
        EditOperation::SetHalfException {
            pair_id,
            mirror_id,
            state,
            ..
        } => mirrored_half::set_exception(doc, pair_id, mirror_id, *state),
        EditOperation::UnlinkHalves { pair_id } => mirrored_half::unlink_pair(doc, pair_id),
        EditOperation::SetCompanionPlacement {
            pair_id,
            targets,
            tweak,
            ..
        } => apply_set_companion_placement(doc, pair_id, targets, tweak.as_ref()),
        _ => return None,
    })
}
