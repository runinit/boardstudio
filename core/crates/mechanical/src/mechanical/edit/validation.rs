//! Profile, mount, opening and dimension validation.

use super::super::change::MechanicalDimension;
use crate::model::*;

#[derive(Clone, Copy)]
pub(super) enum ProfileTargetKind {
    Switch,
    Stabilizer,
    ImportedGeometry,
}

pub(super) fn validate_profile_target<'a>(
    document: &'a ProjectDoc,
    board_id: &str,
    configuration: &MechanicalConfiguration,
    definition_id: &str,
    target_kind: ProfileTargetKind,
) -> Result<(&'a Part, &'a PartDefinition), String> {
    if configuration.board_id != board_id {
        return Err("The mechanical configuration belongs to another board.".into());
    }
    if configuration
        .profiles
        .iter()
        .any(|profile| profile.definition_id == definition_id)
    {
        return Err("A mechanical profile is already assigned to this part type.".into());
    }
    let board = document
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .ok_or_else(|| "The selected board is no longer available.".to_owned())?;
    let part = document
        .parts
        .iter()
        .find(|part| board.part_ids.contains(&part.id) && part.definition_id == definition_id);
    let definition = document
        .definitions
        .iter()
        .find(|definition| definition.id == definition_id);
    part.zip(definition)
        .filter(|(part, definition)| match target_kind {
            ProfileTargetKind::Switch => crate::mechanical::rules::is_switch_definition(
                definition,
                part.generator_parameters.as_ref(),
            ),
            ProfileTargetKind::Stabilizer => true,
            ProfileTargetKind::ImportedGeometry => definition.kicad_source.is_some(),
        })
        .ok_or_else(|| {
            "The selected part type is not available for this profile assignment.".into()
        })
}

pub(super) fn find_item_mut<'a, T>(
    items: &'a mut [T],
    matches: impl Fn(&T) -> bool,
    unavailable: &str,
) -> Result<&'a mut T, String> {
    items
        .iter_mut()
        .find(|item| matches(item))
        .ok_or_else(|| unavailable.into())
}

pub(super) fn upsert_item<T>(items: &mut Vec<T>, value: T, key: impl Fn(&T) -> &str) {
    if let Some(existing) = items
        .iter_mut()
        .find(|existing| key(existing) == key(&value))
    {
        *existing = value;
    } else {
        items.push(value);
    }
}

pub(super) fn validate_gasket_anchor_selection(
    support_id: &str,
    anchors: &[MechanicalGasketAnchor],
    check_unique_ids: bool,
) -> Result<(), String> {
    if support_id.is_empty()
        || anchors.is_empty()
        || anchors.len() > 2
        || !anchors.iter().any(|anchor| anchor.id == *support_id)
    {
        return Err("The selected gasket support is no longer available.".into());
    }
    if check_unique_ids {
        let mut ids = std::collections::HashSet::new();
        if anchors
            .iter()
            .any(|anchor| anchor.id.is_empty() || !ids.insert(&anchor.id))
        {
            return Err("The linked gasket support selection is invalid.".into());
        }
    }
    Ok(())
}
/// Shared identity, region, anchor, and length checks for gasket supports
/// (`is_rail = false`) and magnetic rails (`is_rail = true`). Error prose
/// matches the previous per-kind validators.
fn validate_anchored_placement<'a>(
    is_rail: bool,
    id: &'a str,
    region_id: &str,
    outline_key: &str,
    anchor: f64,
    length: Option<f64>,
    ids: &mut std::collections::HashSet<&'a str>,
) -> Result<(), String> {
    let (display, lower) = if is_rail {
        ("Magnetic rail", "magnetic rail")
    } else {
        ("Gasket support", "gasket support")
    };
    if id.is_empty() {
        return Err(format!("The {lower} id must not be empty."));
    }
    if !ids.insert(id) {
        return Err(format!("Duplicate {lower} id {id:?}."));
    }
    for (value, association) in [(region_id, "region"), (outline_key, "outline")] {
        if value.trim().is_empty() {
            return Err(format!(
                "{display} {id:?} needs a non-empty {association} association."
            ));
        }
    }
    if !anchor.is_finite() {
        if is_rail {
            return Err(format!(
                "Magnetic rail {id:?} anchor must be finite (got {anchor})."
            ));
        }
        return Err(format!(
            "{display} {id:?} anchor ({anchor}) must be within [0, 1]."
        ));
    }
    if !(0.0..=1.0).contains(&anchor) {
        return Err(format!(
            "{display} {id:?} anchor ({anchor}) must be within [0, 1]."
        ));
    }
    // Saved placements may carry non-standard (legacy or imported) lengths; a
    // position-only drag must not reject them. Standard cut lengths are enforced
    // only when the length itself is edited (`validate_dimension`).
    if let Some(length) = length
        && (!length.is_finite() || length <= 0.0)
    {
        return Err(if is_rail {
            format!("Magnetic rail {id:?} length ({length}) must be finite and positive.")
        } else {
            format!("Gasket support {id:?} length: must be finite and positive.")
        });
    }
    Ok(())
}

pub(super) fn validate_gasket_support_anchors(
    anchors: &[MechanicalGasketAnchor],
) -> Result<(), String> {
    let mut ids = std::collections::HashSet::new();
    for anchor in anchors {
        validate_anchored_placement(
            false,
            &anchor.id,
            &anchor.region_id,
            &anchor.outline_key,
            anchor.anchor,
            anchor.length,
            &mut ids,
        )?;
        if let Some(width) = anchor.width
            && !(width.is_finite() && width >= 0.5)
        {
            return Err(format!(
                "Gasket support {:?} width: Pad width must be at least 0.5 mm.",
                anchor.id
            ));
        }
    }
    Ok(())
}

/// Rejects empty or duplicate identities, a missing outline association, a
/// perimeter anchor outside `[0, 1]` and a non-positive or non-finite length.
pub(super) fn validate_rail_anchors(rails: &[MagneticRailAnchor]) -> Result<(), String> {
    if rails.is_empty() {
        return Err("At least one magnetic rail placement is required.".into());
    }
    let mut ids = std::collections::HashSet::new();
    for rail in rails {
        validate_anchored_placement(
            true,
            &rail.id,
            &rail.region_id,
            &rail.outline_key,
            rail.anchor,
            rail.length,
            &mut ids,
        )?;
    }
    Ok(())
}

pub(super) fn validate_mounts<'a>(
    mounts: impl IntoIterator<Item = &'a Mount>,
) -> Result<(), String> {
    let mut ids = std::collections::HashSet::new();
    for mount in mounts {
        if mount.id.is_empty() || !ids.insert(mount.id.as_str()) {
            return Err("Mount IDs must be non-empty and unique.".into());
        }
        if !coordinate_is_valid(mount.at.x) || !coordinate_is_valid(mount.at.y) {
            return Err("Mount positions must be finite and within ±1,000,000 mm.".into());
        }
        validate_mount_positive(mount.hole_diameter, "Hole diameter")?;
        if let Some(diameter) = mount.boss_diameter {
            validate_mount_positive(diameter, "Boss diameter")?;
            if diameter <= mount.hole_diameter {
                return Err("Boss diameter must exceed hole diameter.".into());
            }
        }
        if mount.kind == MountKind::Boss {
            validate_mount_positive(mount.height.unwrap_or(5.0), "Boss height")?;
        }
    }
    Ok(())
}

pub(super) fn valid_profile_polygons(polygons: &[Vec<Vec2>]) -> bool {
    polygons
        .iter()
        .all(|polygon| crate::geometry2d::is_finite_polygon(polygon))
}

pub(super) fn validate_profile_openings(
    openings: &[CaseOpening],
    label: &str,
) -> Result<(), String> {
    for (index, opening) in openings.iter().enumerate() {
        validate_opening_geometry(&opening.points, opening.z, opening.height, label, index)?;
    }
    Ok(())
}

pub(super) fn coordinate_is_valid(value: f64) -> bool {
    value.is_finite() && value.abs() <= boardstudio_contracts::MAX_COORDINATE_MM
}

pub(super) fn validate_opening_geometry(
    points: &[Vec2],
    z: f64,
    height: f64,
    label: &str,
    index: usize,
) -> Result<(), String> {
    if points.len() < 3
        || points
            .iter()
            .any(|point| !coordinate_is_valid(point.x) || !coordinate_is_valid(point.y))
    {
        return Err(format!(
            "{label} {} needs at least three vertices with finite coordinates within ±1,000,000 mm.",
            index + 1
        ));
    }
    if !crate::case::valid_opening_polygon(points) {
        return Err(format!(
            "{label} {} needs a simple polygon with nonzero area.",
            index + 1
        ));
    }
    if !coordinate_is_valid(z) {
        return Err(format!(
            "{label} {} bottom Z must be a finite coordinate within ±1,000,000 mm.",
            index + 1
        ));
    }
    if !height.is_finite() || height < 0.1 {
        return Err(format!(
            "{label} {} height must be at least 0.1 mm.",
            index + 1
        ));
    }
    Ok(())
}

pub(super) fn validate_openings(openings: &[MechanicalOpening]) -> Result<(), String> {
    for (index, opening) in openings.iter().enumerate() {
        validate_opening_geometry(
            &opening.points(),
            opening.z,
            opening.height,
            "Access opening",
            index,
        )?;
    }
    Ok(())
}

pub(super) fn validate_mount_positive(value: f64, label: &str) -> Result<(), String> {
    if value.is_finite() && value > 0.0 {
        Ok(())
    } else {
        Err(format!("{label} must be a finite value greater than zero."))
    }
}

enum DimensionAction {
    Config(fn(&mut MechanicalConfiguration, f64)),
}

fn classify_dimension(field: MechanicalDimension) -> DimensionAction {
    use MechanicalDimension::*;
    match field {
        PlateThickness => DimensionAction::Config(|c, v| c.plate_thickness = v),
        PlateFoamThickness => DimensionAction::Config(|c, v| c.plate_foam_thickness = v),
        PcbThickness => DimensionAction::Config(|c, v| c.pcb_thickness = v),
        BottomFoamThickness => DimensionAction::Config(|c, v| c.bottom_foam_thickness = v),
        BottomThickness => DimensionAction::Config(|c, v| c.bottom_thickness = v),
        WallThickness => DimensionAction::Config(|c, v| c.wall_thickness = v),
        Clearance => DimensionAction::Config(|c, v| c.clearance = v),
        OpeningAllowance => DimensionAction::Config(|c, v| c.opening_allowance = Some(v)),
    }
}

pub(super) fn set_dimension(
    configuration: &mut MechanicalConfiguration,
    field: MechanicalDimension,
    value: f64,
) -> Result<(), String> {
    match classify_dimension(field) {
        DimensionAction::Config(set) => set(configuration, value),
    }
    Ok(())
}

pub(super) fn validate_dimension(field: MechanicalDimension, value: f64) -> Result<(), String> {
    use MechanicalDimension::*;
    let (valid, message) = match field {
        OpeningAllowance => (
            (-1.0..=1.0).contains(&value),
            "Opening allowance must be between −1 and 1 mm.",
        ),
        PlateThickness | PcbThickness | BottomThickness | WallThickness => (
            value > 0.0,
            "Mechanical dimensions must be finite and greater than zero.",
        ),
        Clearance => (value >= 0.0, "Clearance must be nonnegative."),
        PlateFoamThickness | BottomFoamThickness => {
            (value >= 0.0, "Foam thickness must be nonnegative.")
        }
    };
    if valid && value.is_finite() {
        Ok(())
    } else {
        Err(message.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mount(hole_diameter: f64, boss_diameter: Option<f64>, height: Option<f64>) -> Mount {
        Mount {
            id: "m".into(),
            at: Vec2 { x: 0.0, y: 0.0 },
            kind: MountKind::Boss,
            hole_diameter,
            boss_diameter,
            height,
        }
    }

    fn default_hardware() -> InternalClosureHardware {
        InternalClosureHardware::default_m2()
    }

    #[test]
    fn dimensions_reject_zero_for_positive_fields_and_bound_both_coordinate_signs() {
        use MechanicalDimension::*;
        for field in [PlateThickness, PcbThickness, BottomThickness, WallThickness] {
            assert!(validate_dimension(field, 0.).is_err(), "{field:?}");
            assert!(validate_dimension(field, 0.1).is_ok(), "{field:?}");
        }
        // Mount dimensions validate through the mount collection validator:
        // hole/boss diameters and boss height must be positive.
        assert!(validate_mounts([mount(2.2, None, None)].iter()).is_ok());
        assert!(validate_mounts([mount(0., None, None)].iter()).is_err());
        assert!(validate_mounts([mount(2.2, Some(0.), None)].iter()).is_err());
        assert!(validate_mounts([mount(2.2, None, Some(0.))].iter()).is_err());
        assert!(validate_mounts([mount(0.1, Some(0.3), Some(0.1))].iter()).is_ok());
        // Closure roof thickness validates through the closure hardware.
        let mut hardware = default_hardware();
        hardware.roof = 0.0;
        assert!(hardware.validate().is_err());
        hardware.roof = 0.1;
        assert!(hardware.validate().is_ok());
        // Opening point coordinates are bounded by the coordinate limit, both signs.
        let limit = boardstudio_contracts::MAX_COORDINATE_MM;
        let square = |limit_x: f64| {
            [
                Vec2 { x: 0.0, y: 0.0 },
                Vec2 { x: limit_x, y: 0.0 },
                Vec2 { x: limit_x, y: 3.0 },
                Vec2 { x: 0.0, y: 3.0 },
            ]
        };
        for coordinate in [-limit - 1., limit + 1., f64::NAN, f64::INFINITY] {
            assert!(validate_opening_geometry(&square(coordinate), 0., 1., "Opening", 0).is_err());
        }
        assert!(validate_opening_geometry(&square(-limit), 0., 1., "Opening", 0).is_ok());
        assert!(validate_opening_geometry(&square(limit), 0., 1., "Opening", 0).is_ok());
        assert!(validate_dimension(BottomFoamThickness, 0.).is_ok());
        // Gasket support cut lengths must be standard: >= 20 mm in 10 mm steps.
        let standard = crate::mechanical::rules::is_standard_gasket_support_length;
        for bad_gasket_len in [0., 5., 10., 15., 19.9, 25., 32., f64::NAN] {
            assert!(
                !standard(bad_gasket_len),
                "expected {bad_gasket_len} to be rejected"
            );
        }
        for good_gasket_len in [20., 30., 40., 80., 120.] {
            assert!(
                standard(good_gasket_len),
                "expected {good_gasket_len} to be accepted"
            );
        }
    }

    #[test]
    fn closure_dimensions_name_their_field() {
        for (set, label) in [
            (
                (|hardware: &mut InternalClosureHardware| hardware.thread_diameter = 0.0)
                    as fn(&mut InternalClosureHardware),
                "Closure hardware thread_diameter",
            ),
            (
                (|hardware: &mut InternalClosureHardware| hardware.pitch = 0.0)
                    as fn(&mut InternalClosureHardware),
                "Closure hardware pitch",
            ),
            (
                (|hardware: &mut InternalClosureHardware| hardware.head_diameter = 0.0)
                    as fn(&mut InternalClosureHardware),
                "Closure hardware head_diameter",
            ),
            (
                (|hardware: &mut InternalClosureHardware| hardware.head_height = 0.0)
                    as fn(&mut InternalClosureHardware),
                "Closure hardware head_height",
            ),
            (
                (|hardware: &mut InternalClosureHardware| hardware.hole_diameter = 0.0)
                    as fn(&mut InternalClosureHardware),
                "Closure hardware hole_diameter",
            ),
            (
                (|hardware: &mut InternalClosureHardware| hardware.insert_diameter = 0.0)
                    as fn(&mut InternalClosureHardware),
                "Closure hardware insert_diameter",
            ),
            (
                (|hardware: &mut InternalClosureHardware| hardware.insert_length = 0.0)
                    as fn(&mut InternalClosureHardware),
                "Closure hardware insert_length",
            ),
            (
                (|hardware: &mut InternalClosureHardware| hardware.seat_diameter = 0.0)
                    as fn(&mut InternalClosureHardware),
                "Closure hardware seat_diameter",
            ),
            (
                (|hardware: &mut InternalClosureHardware| hardware.seat_depth = 0.0)
                    as fn(&mut InternalClosureHardware),
                "Closure hardware seat_depth",
            ),
            (
                (|hardware: &mut InternalClosureHardware| hardware.engagement = 0.0)
                    as fn(&mut InternalClosureHardware),
                "Closure hardware engagement",
            ),
            (
                (|hardware: &mut InternalClosureHardware| hardware.bottoming_clearance = 0.0)
                    as fn(&mut InternalClosureHardware),
                "Closure hardware bottoming_clearance",
            ),
            (
                (|hardware: &mut InternalClosureHardware| hardware.roof = 0.0)
                    as fn(&mut InternalClosureHardware),
                "Closure hardware roof",
            ),
            (
                (|hardware: &mut InternalClosureHardware| hardware.surround = 0.0)
                    as fn(&mut InternalClosureHardware),
                "Closure hardware surround",
            ),
            (
                (|hardware: &mut InternalClosureHardware| hardware.seat_lead_depth = 0.0)
                    as fn(&mut InternalClosureHardware),
                "Closure hardware seat_lead_depth",
            ),
            (
                (|hardware: &mut InternalClosureHardware| hardware.seat_lead_diameter = 0.0)
                    as fn(&mut InternalClosureHardware),
                "Closure hardware seat_lead_diameter",
            ),
            (
                (|hardware: &mut InternalClosureHardware| hardware.bearing_thickness = 0.0)
                    as fn(&mut InternalClosureHardware),
                "Closure hardware bearing_thickness",
            ),
        ] {
            let mut hardware = default_hardware();
            set(&mut hardware);
            let error = hardware.validate().expect_err("zero rejected");
            assert!(error.contains(label), "{error:?} names {label}");
        }
        // A known-good hardware validates clean.
        assert!(default_hardware().validate().is_ok());
        // Non-closure positive fields keep the generic message.
        let error = validate_dimension(MechanicalDimension::PlateThickness, 0.0)
            .expect_err("zero rejected");
        assert!(
            !error.contains("Closure"),
            "generic message names no closure field: {error:?}"
        );
    }

    #[test]
    fn opening_validation_rejects_degenerate_crossed_and_unbounded_geometry() {
        for points in [
            [[0., 0.], [3., 0.], [5., 0.], [7., 0.]],
            [[0., 0.], [8., 8.], [0., 8.], [6., 0.]],
            [[0., 0.], [1_000_001., 0.], [3., 3.], [0., 3.]],
        ] {
            assert!(
                validate_opening_geometry(
                    &points.map(|[x, y]| Vec2 { x, y }),
                    0.,
                    1.,
                    "Opening",
                    0
                )
                .is_err()
            );
        }
    }
}
