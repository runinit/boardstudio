use super::*;

#[test]
fn dimension_ranges_bound_signed_coordinates_and_positive_counts() {
    use MechanicalDimension as D;
    let (coordinate_min, coordinate_max, _) = dimension_range(D::MountPositionX);
    assert_eq!(
        (coordinate_min, coordinate_max),
        (-MAX_COORDINATE_MM, Some(MAX_COORDINATE_MM))
    );
    for (field, expected) in [
        (D::OpeningAllowance, (-1.0, Some(1.0), 0.1)),
        (D::BatteryWidth, (0.1, Some(MAX_COORDINATE_MM), 0.1)),
        (D::HardwareQuantity, (1.0, Some(f64::from(u32::MAX)), 1.0)),
        (
            D::GasketSupportLength,
            (20.0, Some(MAX_COORDINATE_MM), 10.0),
        ),
        (D::GasketSupportWidth, (0.5, Some(MAX_COORDINATE_MM), 0.5)),
        (D::PlateThickness, (0.001, Some(MAX_COORDINATE_MM), 0.1)),
        (D::BatteryAngle, (-180.0, Some(180.0), 1.0)),
    ] {
        assert_eq!(dimension_range(field), expected);
    }
}

#[test]
fn patches_report_their_variant_name_as_the_field_id() {
    assert_eq!(MechanicalSettingsPatch::Enable.field_id(), "Enable");
    assert_eq!(
        MechanicalSettingsPatch::SetBatteryEnabled(true).field_id(),
        "SetBatteryEnabled"
    );
}
