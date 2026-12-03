//! Layer profile resolution and the resolved layer stack.

use super::foam::subtract_foam_exclusions;
use super::profiles::{
    inferred_switch_family, is_legacy_mx_stabilizer, is_switch_position, normalized_processes,
    supports_both_choc_versions, switch_mounting_datum,
};
use super::types::{MechanicalResolver, builtin_profile};
use crate::model::*;

pub(super) struct ResolutionInputs {
    pub(super) config: MechanicalConfiguration,
    pub(super) incompatible_switches: Vec<String>,
}

/// Resolve configuration and switch fit before any geometry is emitted.
/// Keeping this stage independent makes profile authority and fit diagnostics
/// testable without coupling them to case construction.
pub(super) fn resolve_profiles(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
) -> Option<ResolutionInputs> {
    let board = document
        .boards
        .iter()
        .find(|board| board.id == config.board_id)?;
    let switch_parts = document
        .parts
        .iter()
        .filter_map(|part| {
            if !board.part_ids.contains(&part.id) {
                return None;
            }
            let definition = document
                .definitions
                .iter()
                .find(|definition| definition.id == part.definition_id)?;
            is_switch_position(part, definition).then_some((part, definition))
        })
        .collect::<Vec<_>>();
    let mut effective_config = config.clone();
    for definition in &document.definitions {
        if let Some(profile) = &definition.mechanical_profile
            && !config
                .profiles
                .iter()
                .any(|entry| entry.definition_id == definition.id)
        {
            let mut inherited = profile.clone();
            inherited.definition_id = definition.id.clone();
            effective_config.profiles.push(inherited);
        }
    }
    // Inferred profiles are cached by definition for cutouts, but a part can
    // override its definition's generator flags. Fit checks need the pre-inference
    // assignments to preserve those per-part choices.
    let authored_family = |part: &Part, definition: &PartDefinition| {
        config
            .profiles
            .iter()
            .find(|profile| profile.definition_id == part.definition_id)
            .or(definition.mechanical_profile.as_ref())
            .and_then(|profile| profile.switch_family)
    };
    let family_for = |part: &Part, definition: &PartDefinition| {
        authored_family(part, definition).or_else(|| inferred_switch_family(part, definition))
    };
    effective_config.pcb_thickness = board.thickness;
    if effective_config.battery.is_none() {
        effective_config.battery_height = 0.0;
    }
    effective_config.part_processes = Some(normalized_processes(&effective_config));
    for (part, definition) in &switch_parts {
        let Some(family) = family_for(part, definition) else {
            continue;
        };
        if !effective_config
            .profiles
            .iter()
            .any(|profile| profile.definition_id == part.definition_id)
            && let Ok(mut profile) = builtin_profile(
                part.definition_id.clone(),
                family.builtin_profile(),
                switch_mounting_datum(family) - effective_config.plate_thickness,
            )
        {
            profile.switch_family = Some(family);
            effective_config.profiles.push(profile);
        }
        if let Some(profile) = effective_config
            .profiles
            .iter_mut()
            .find(|profile| profile.definition_id == part.definition_id)
        {
            profile.switch_family.get_or_insert(family);
        }
    }
    for profile in &mut effective_config.profiles {
        if profile.switch_family.is_none() && is_legacy_mx_stabilizer(profile) {
            profile.switch_family = Some(MechanicalSwitchFamily::Mx);
        }
        // Family compatibility also applies to separate stabilizer definitions.
        if let Some(family) = profile.switch_family {
            profile.plate_to_pcb = switch_mounting_datum(family) - effective_config.plate_thickness;
        }
    }
    let resolved_family = switch_parts
        .iter()
        .find_map(|(part, definition)| family_for(part, definition));
    let mut incompatible_switches = resolved_family
        .map(|family| {
            let datum = switch_mounting_datum(family);
            switch_parts
                .iter()
                .filter_map(|(part, definition)| {
                    let other = family_for(part, definition)?;
                    ((switch_mounting_datum(other) - datum).abs() > 0.001)
                        .then_some(part.id.clone())
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for (part, definition) in &switch_parts {
        let assigned = authored_family(part, definition);
        let inferred = inferred_switch_family(part, definition);
        let supported_override = assigned == Some(MechanicalSwitchFamily::ChocV2)
            && supports_both_choc_versions(part, definition);
        if assigned.is_some() && inferred.is_some() && assigned != inferred && !supported_override {
            incompatible_switches.push(part.id.clone());
        }
    }
    incompatible_switches.sort();
    incompatible_switches.dedup();
    if let Some(family) = resolved_family {
        effective_config.plate_to_pcb =
            switch_mounting_datum(family) - effective_config.plate_thickness;
    }
    if let Some(architecture) = &effective_config.architecture {
        match architecture {
            EnclosureArchitecture::Tray => {
                effective_config.mount = MechanicalMount::Tray;
            }
            EnclosureArchitecture::Rigid {
                integrated_plate_frame,
                bottom_style,
                middle_frame,
            } => {
                effective_config.mount = MechanicalMount::Rigid;
                effective_config.integrated_plate_frame = *integrated_plate_frame;
                if bottom_style.is_some() {
                    effective_config.bottom_style = bottom_style.clone();
                }
                effective_config.middle_frame = Some(*middle_frame);
            }
            EnclosureArchitecture::Gasket { .. } => {
                effective_config.mount = MechanicalMount::Gasket;
            }
            EnclosureArchitecture::IntegratedPlate { .. } => {
                effective_config.mount = MechanicalMount::Rigid;
                effective_config.integrated_plate_frame = true;
            }
            EnclosureArchitecture::TopMount { .. }
            | EnclosureArchitecture::BottomMount { .. }
            | EnclosureArchitecture::Sandwich { .. }
            | EnclosureArchitecture::TwoPiece { .. } => {
                effective_config.mount = MechanicalMount::Rigid;
            }
        }
    }
    if effective_config.mount == MechanicalMount::Gasket && effective_config.gasket_travel.is_none()
    {
        effective_config.gasket_travel = Some(super::gasket::INTERNAL_GASKET_TRAVEL);
    }
    Some(ResolutionInputs {
        config: effective_config,
        incompatible_switches,
    })
}

pub(super) fn build_stack(
    config: &MechanicalConfiguration,
    pcb_bottom: f64,
    bottom_foam_z: f64,
    battery_z: f64,
    battery_height: f64,
    bottom_z: f64,
) -> Vec<MechanicalStackLayer> {
    [
        ("plate", config.plate_to_pcb, config.plate_thickness),
        ("plate-foam", 0.0, config.plate_foam_thickness),
        ("pcb", pcb_bottom, config.pcb_thickness),
        ("bottom-foam", bottom_foam_z, config.bottom_foam_thickness),
        ("battery", battery_z, battery_height),
        ("bottom", bottom_z, config.bottom_thickness),
    ]
    .into_iter()
    .filter(|(_, _, thickness)| *thickness > 0.0)
    .map(|(id, z, thickness)| MechanicalStackLayer {
        id: id.into(),
        z,
        thickness,
    })
    .collect()
}

pub(super) fn frame_dimensions_are_valid(config: &MechanicalConfiguration) -> bool {
    config.wall_thickness.is_finite()
        && config.wall_thickness > 0.0
        && config.clearance.is_finite()
        && config.clearance >= 0.0
}

pub(super) fn dimensions_are_valid(config: &MechanicalConfiguration) -> bool {
    let dimensions = [
        config.plate_thickness,
        config.pcb_thickness,
        config.bottom_thickness,
        config.plate_to_pcb,
    ];
    let clearances = [
        config.plate_foam_thickness,
        config.bottom_foam_thickness,
        config.battery_height,
    ];
    frame_dimensions_are_valid(config)
        && dimensions
            .iter()
            .all(|value| value.is_finite() && *value > 0.0)
        && clearances
            .iter()
            .all(|value| value.is_finite() && *value >= 0.0)
}

pub(super) fn resolve_foam_contours(
    base: &[Contour],
    clearances: &[Contour],
) -> Result<Vec<Contour>, String> {
    if clearances.is_empty() {
        return Ok(base.to_vec());
    }
    subtract_foam_exclusions(base, clearances)
}

pub(super) fn union_plate_cutouts(
    resolver: &mut MechanicalResolver<'_>,
    contours: Vec<Contour>,
) -> Vec<Contour> {
    use crate::geometry2d::{overlaps, points_bounds, ring_distance};
    const CONTACT: f64 = 1e-9;

    // Always report cutouts that cross or lie outside the plate boundary, even when
    // no two cutouts overlap each other.
    for (index, hole) in contours
        .iter()
        .enumerate()
        .filter(|(_, contour)| contour.hole)
    {
        if !contours
            .iter()
            .filter(|contour| !contour.hole)
            .any(|outer| {
                hole.points
                    .iter()
                    .all(|&point| boardstudio_contracts::polygon_contains(&outer.points, point))
                    && ring_distance(&outer.points, &hole.points) > CONTACT
            })
        {
            resolver.issue(
                &format!("outside:{index}"),
                Severity::Error,
                "A cutout crosses or lies outside the plate boundary.",
                vec!["plate".into()],
            );
        }
    }
    let holes: Vec<_> = contours
        .iter()
        .filter(|contour| contour.hole)
        .map(|hole| (hole, points_bounds(&hole.points)))
        .collect();
    if !holes
        .iter()
        .enumerate()
        .any(|(index, (a, (min_a, max_a)))| {
            holes[..index].iter().any(|(b, (min_b, max_b))| {
                max_a.x + CONTACT >= min_b.x
                    && max_b.x + CONTACT >= min_a.x
                    && max_a.y + CONTACT >= min_b.y
                    && max_b.y + CONTACT >= min_a.y
                    && (overlaps(&a.points, &b.points)
                        || ring_distance(&a.points, &b.points) <= CONTACT)
            })
        })
    {
        return contours;
    }
    match subtract_foam_exclusions(&contours, &[]) {
        Ok(contours) => contours,
        Err(message) => {
            resolver.issue(
                "plate-cutouts",
                Severity::Error,
                &message,
                vec!["plate".into()],
            );
            contours
        }
    }
}
