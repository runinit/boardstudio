//! Profile, mount, opening and dimension validation.

use super::super::change::{MechanicalDimension, MechanicalMountCollection};
use crate::model::*;

pub(super) fn closure_hardware_mut(
    configuration: &mut MechanicalConfiguration,
) -> Result<&mut InternalClosureHardware, String> {
    configuration
        .internal_gasket
        .as_mut()
        .map(|settings| &mut settings.hardware)
        .ok_or_else(|| "Internal gasket closure hardware is no longer available.".into())
}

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

pub(super) fn mount_collection_mut(
    configuration: &mut MechanicalConfiguration,
    collection: MechanicalMountCollection,
) -> &mut Vec<Mount> {
    match collection {
        MechanicalMountCollection::Suspension => &mut configuration.mounts,
        MechanicalMountCollection::Closure => {
            configuration.closure_mounts.get_or_insert_with(Vec::new)
        }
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
pub(super) fn validate_gasket_support_anchors(
    anchors: &[MechanicalGasketAnchor],
) -> Result<(), String> {
    let mut ids = std::collections::HashSet::new();
    for anchor in anchors {
        if anchor.id.is_empty() {
            return Err("The gasket support id must not be empty.".into());
        }
        if !ids.insert(&anchor.id) {
            return Err(format!("Duplicate gasket support id {:?}.", anchor.id));
        }
        if anchor.region_id.trim().is_empty() {
            return Err(format!(
                "Gasket support {:?} needs a non-empty region association.",
                anchor.id
            ));
        }
        if anchor.outline_key.trim().is_empty() {
            return Err(format!(
                "Gasket support {:?} needs a non-empty outline association.",
                anchor.id
            ));
        }
        if !anchor.anchor.is_finite() || !(0.0..=1.0).contains(&anchor.anchor) {
            return Err(format!(
                "Gasket support {:?} anchor ({}) must be within [0, 1].",
                anchor.id, anchor.anchor
            ));
        }
        // Saved placements may carry non-standard (legacy or imported) lengths; a
        // position-only drag must not reject them. Standard cut lengths are enforced
        // only when the length itself is edited (`validate_dimension`).
        if let Some(length) = anchor.length
            && (!length.is_finite() || length <= 0.0)
        {
            return Err(format!(
                "Gasket support {:?} length: must be finite and positive.",
                anchor.id
            ));
        }
        if let Some(width) = anchor.width {
            validate_dimension(MechanicalDimension::GasketSupportWidth, width)
                .map_err(|message| format!("Gasket support {:?} width: {message}", anchor.id))?;
        }
    }
    Ok(())
}

pub(super) fn validate_mounts(mounts: &[Mount]) -> Result<(), String> {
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
    Closure(fn(&mut InternalClosureHardware) -> &mut f64),
    Battery(fn(&mut MechanicalBattery, f64)),
    NeedsSelection(&'static str, bool),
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
        MountPositionX | MountPositionY | MountHoleDiameter | MountBossDiameter
        | MountBossHeight => DimensionAction::NeedsSelection(
            "Mount dimensions require a current mount selection.",
            false,
        ),
        GasketSupportLength | GasketSupportWidth => DimensionAction::NeedsSelection(
            "Gasket support dimensions require a current support selection.",
            false,
        ),
        OpeningBottomZ | OpeningHeight | OpeningPointX | OpeningPointY => {
            DimensionAction::NeedsSelection(
                "Opening dimensions require a current access opening selection.",
                true,
            )
        }
        CriticalFitFromX | CriticalFitFromY | CriticalFitToX | CriticalFitToY => {
            DimensionAction::NeedsSelection(
                "Critical-fit endpoint dimensions require a current fit selection.",
                false,
            )
        }
        HardwareLength | HardwareQuantity => DimensionAction::NeedsSelection(
            "Hardware dimensions require a current hardware selection.",
            false,
        ),
        ClosureThreadDiameter => DimensionAction::Closure(|h| &mut h.thread_diameter),
        ClosurePitch => DimensionAction::Closure(|h| &mut h.pitch),
        ClosureHeadDiameter => DimensionAction::Closure(|h| &mut h.head_diameter),
        ClosureHeadHeight => DimensionAction::Closure(|h| &mut h.head_height),
        ClosureHoleDiameter => DimensionAction::Closure(|h| &mut h.hole_diameter),
        ClosureInsertDiameter => DimensionAction::Closure(|h| &mut h.insert_diameter),
        ClosureInsertLength => DimensionAction::Closure(|h| &mut h.insert_length),
        ClosureSeatDiameter => DimensionAction::Closure(|h| &mut h.seat_diameter),
        ClosureSeatDepth => DimensionAction::Closure(|h| &mut h.seat_depth),
        ClosureEngagement => DimensionAction::Closure(|h| &mut h.engagement),
        ClosureThreadStart => DimensionAction::Closure(|h| &mut h.thread_start),
        ClosureTipAllowance => DimensionAction::Closure(|h| &mut h.tip_allowance),
        ClosureBottomingClearance => DimensionAction::Closure(|h| &mut h.bottoming_clearance),
        ClosureRoof => DimensionAction::Closure(|h| &mut h.roof),
        ClosureSurround => DimensionAction::Closure(|h| &mut h.surround),
        ClosureSeatLeadDepth => DimensionAction::Closure(|h| &mut h.seat_lead_depth),
        ClosureSeatLeadDiameter => DimensionAction::Closure(|h| &mut h.seat_lead_diameter),
        ClosureBearingThickness => DimensionAction::Closure(|h| &mut h.bearing_thickness),
        // A resized cell becomes a custom size and keeps its exit on the same edge.
        BatteryWidth => DimensionAction::Battery(|b, v| resize_battery(b, Vec3 { x: v, ..b.size })),
        BatteryDepth => DimensionAction::Battery(|b, v| resize_battery(b, Vec3 { y: v, ..b.size })),
        BatteryHeight => {
            DimensionAction::Battery(|b, v| resize_battery(b, Vec3 { z: v, ..b.size }))
        }
        BatteryCableWidth => DimensionAction::Battery(|b, v| b.cable_width = Some(v)),
        // Moving the cell carries its cable exit along.
        BatteryPositionX => DimensionAction::Battery(|b, v| {
            b.cable_exit.x += v - b.at.x;
            b.at.x = v;
        }),
        BatteryPositionY => DimensionAction::Battery(|b, v| {
            b.cable_exit.y += v - b.at.y;
            b.at.y = v;
        }),
        BatteryCableExitX => DimensionAction::Battery(|b, v| b.cable_exit.x = v),
        BatteryCableExitY => DimensionAction::Battery(|b, v| b.cable_exit.y = v),
        // Rotating the cell carries its cable exit around the cell's own origin.
        BatteryAngle => DimensionAction::Battery(|b, v| {
            let next = boardstudio_model::model::normalize_battery_angle_deg(v);
            let delta = next - b.angle_deg;
            let relative = Vec2 {
                x: b.cable_exit.x - b.at.x,
                y: b.cable_exit.y - b.at.y,
            };
            let (sin, cos) = delta.to_radians().sin_cos();
            let rotated = crate::geometry2d::rotate_point(relative, sin, cos);
            b.cable_exit = Vec2 {
                x: b.at.x + rotated.x,
                y: b.at.y + rotated.y,
            };
            b.angle_deg = next;
        }),
    }
}

fn resize_battery(battery: &mut MechanicalBattery, size: Vec3) {
    battery.cable_exit = crate::mechanical::resized_battery_exit(battery, size);
    battery.size = size;
    battery.preset = None;
}

pub(super) fn dimension_skips_process_normalization(field: MechanicalDimension) -> bool {
    matches!(
        classify_dimension(field),
        DimensionAction::Closure(_)
            | DimensionAction::Battery(_)
            | DimensionAction::NeedsSelection(_, true)
    )
}

pub(super) fn set_dimension(
    configuration: &mut MechanicalConfiguration,
    field: MechanicalDimension,
    value: f64,
) -> Result<(), String> {
    match classify_dimension(field) {
        DimensionAction::Config(set) => set(configuration, value),
        DimensionAction::Closure(slot) => *slot(closure_hardware_mut(configuration)?) = value,
        DimensionAction::Battery(set) => {
            let battery = configuration
                .battery
                .as_mut()
                .ok_or("The battery envelope was removed before this field update.")?;
            set(battery, value);
        }
        DimensionAction::NeedsSelection(message, _) => return Err(message.into()),
    }
    Ok(())
}

/// Human label for a `Closure*` dimension validation error. Called only
/// for `Closure*` fields; any other field falls back to the generic label.
fn closure_dimension_message(field: MechanicalDimension) -> &'static str {
    use MechanicalDimension::*;
    match field {
        ClosureThreadDiameter => "Closure thread diameter must be finite and greater than zero.",
        ClosurePitch => "Closure thread pitch must be finite and greater than zero.",
        ClosureHeadDiameter => "Closure head diameter must be finite and greater than zero.",
        ClosureHeadHeight => "Closure head height must be finite and greater than zero.",
        ClosureHoleDiameter => "Closure hole diameter must be finite and greater than zero.",
        ClosureInsertDiameter => "Closure insert diameter must be finite and greater than zero.",
        ClosureInsertLength => "Closure insert length must be finite and greater than zero.",
        ClosureSeatDiameter => "Closure seat diameter must be finite and greater than zero.",
        ClosureSeatDepth => "Closure seat depth must be finite and greater than zero.",
        ClosureEngagement => "Closure thread engagement must be finite and greater than zero.",
        ClosureBottomingClearance => {
            "Closure bottoming clearance must be finite and greater than zero."
        }
        ClosureRoof => "Closure roof thickness must be finite and greater than zero.",
        ClosureSurround => "Closure surround thickness must be finite and greater than zero.",
        ClosureSeatLeadDepth => "Closure seat lead-in depth must be finite and greater than zero.",
        ClosureSeatLeadDiameter => {
            "Closure seat lead-in diameter must be finite and greater than zero."
        }
        ClosureBearingThickness => {
            "Closure bearing thickness must be finite and greater than zero."
        }
        _ => "Mechanical dimensions must be finite and greater than zero.",
    }
}

pub(super) fn validate_dimension(field: MechanicalDimension, value: f64) -> Result<(), String> {
    use MechanicalDimension::*;
    let (valid, message) = match field {
        OpeningAllowance => (
            (-1.0..=1.0).contains(&value),
            "Opening allowance must be between −1 and 1 mm.",
        ),
        BatteryWidth | BatteryDepth | BatteryHeight | BatteryCableWidth => (
            value >= 0.1,
            "Battery dimensions and cable width must be at least 0.1 mm.",
        ),
        HardwareLength => (value >= 0.1, "Hardware length must be at least 0.1 mm."),
        OpeningHeight => (
            value >= 0.1,
            "Access opening height must be at least 0.1 mm.",
        ),
        HardwareQuantity => (
            value >= 1.0 && value.fract() == 0.0 && value <= f64::from(u32::MAX),
            "Hardware quantity must be a positive whole number.",
        ),
        GasketSupportLength => (
            crate::mechanical::rules::is_standard_gasket_support_length(value),
            "Cut length must be at least 20 mm in 10 mm increments.",
        ),
        GasketSupportWidth => (value >= 0.5, "Pad width must be at least 0.5 mm."),
        BatteryPositionX | BatteryPositionY | BatteryCableExitX | BatteryCableExitY => (
            coordinate_is_valid(value),
            "Battery positions and cable exits must be finite and within ±1,000,000 mm.",
        ),
        BatteryAngle => (
            (-360.0..=360.0).contains(&value),
            "Battery angle must be finite and between -360 and 360 degrees.",
        ),
        CriticalFitFromX | CriticalFitFromY | CriticalFitToX | CriticalFitToY => (
            coordinate_is_valid(value),
            "Critical-fit coordinates must be finite and within ±1,000,000 mm.",
        ),
        OpeningBottomZ | OpeningPointX | OpeningPointY | MountPositionX | MountPositionY => (
            coordinate_is_valid(value),
            "Mechanical coordinates must be finite and within ±1,000,000 mm.",
        ),
        PlateThickness | PcbThickness | BottomThickness | WallThickness | MountHoleDiameter
        | MountBossDiameter | MountBossHeight => (
            value > 0.0,
            "Mechanical dimensions must be finite and greater than zero.",
        ),
        ClosureThreadDiameter
        | ClosurePitch
        | ClosureHeadDiameter
        | ClosureHeadHeight
        | ClosureHoleDiameter
        | ClosureInsertDiameter
        | ClosureInsertLength
        | ClosureSeatDiameter
        | ClosureSeatDepth
        | ClosureEngagement
        | ClosureBottomingClearance
        | ClosureRoof
        | ClosureSurround
        | ClosureSeatLeadDepth
        | ClosureSeatLeadDiameter
        | ClosureBearingThickness => (value > 0.0, closure_dimension_message(field)),
        _ => (
            value >= 0.0,
            "Mechanical dimensions must be finite and nonnegative.",
        ),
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

    #[test]
    fn dimensions_reject_zero_for_positive_fields_and_bound_both_coordinate_signs() {
        use MechanicalDimension::*;
        for field in [
            PlateThickness,
            PcbThickness,
            BottomThickness,
            WallThickness,
            MountHoleDiameter,
            MountBossDiameter,
            MountBossHeight,
            ClosureRoof,
        ] {
            assert!(validate_dimension(field, 0.).is_err(), "{field:?}");
            assert!(validate_dimension(field, 0.1).is_ok(), "{field:?}");
        }
        let limit = boardstudio_contracts::MAX_COORDINATE_MM;
        for coordinate in [-limit - 1., limit + 1., f64::NAN, f64::INFINITY] {
            assert!(validate_dimension(OpeningPointX, coordinate).is_err());
        }
        assert!(validate_dimension(OpeningPointX, -limit).is_ok());
        assert!(validate_dimension(OpeningPointX, limit).is_ok());
        assert!(validate_dimension(HardwareQuantity, 1.5).is_err());
        assert!(validate_dimension(HardwareQuantity, f64::from(u32::MAX) + 1.).is_err());
        assert!(validate_dimension(BottomFoamThickness, 0.).is_ok());
        for bad_gasket_len in [0., 5., 10., 15., 19.9, 25., 32., f64::NAN] {
            assert!(
                validate_dimension(GasketSupportLength, bad_gasket_len).is_err(),
                "expected {bad_gasket_len} to be rejected"
            );
        }
        for good_gasket_len in [20., 30., 40., 80., 120.] {
            assert!(
                validate_dimension(GasketSupportLength, good_gasket_len).is_ok(),
                "expected {good_gasket_len} to be accepted"
            );
        }
    }

    #[test]
    fn closure_dimensions_name_their_field() {
        use MechanicalDimension::*;
        for (field, label) in [
            (ClosureThreadDiameter, "Closure thread diameter"),
            (ClosurePitch, "Closure thread pitch"),
            (ClosureHeadDiameter, "Closure head diameter"),
            (ClosureHeadHeight, "Closure head height"),
            (ClosureHoleDiameter, "Closure hole diameter"),
            (ClosureInsertDiameter, "Closure insert diameter"),
            (ClosureInsertLength, "Closure insert length"),
            (ClosureSeatDiameter, "Closure seat diameter"),
            (ClosureSeatDepth, "Closure seat depth"),
            (ClosureEngagement, "Closure thread engagement"),
            (ClosureBottomingClearance, "Closure bottoming clearance"),
            (ClosureRoof, "Closure roof thickness"),
            (ClosureSurround, "Closure surround thickness"),
            (ClosureSeatLeadDepth, "Closure seat lead-in depth"),
            (ClosureSeatLeadDiameter, "Closure seat lead-in diameter"),
            (ClosureBearingThickness, "Closure bearing thickness"),
        ] {
            let error = validate_dimension(field, 0.0).expect_err("zero rejected");
            assert!(error.contains(label), "{field:?}: {error:?} names {label}");
            assert!(validate_dimension(field, 0.1).is_ok(), "{field:?} accepts");
        }
        // Non-closure positive fields keep the generic message.
        let error = validate_dimension(PlateThickness, 0.0).expect_err("zero rejected");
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
