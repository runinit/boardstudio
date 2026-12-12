use super::*;
use boardstudio_core_mechanical::mechanical::change::BatteryChange;

#[test]
fn dimension_ranges_bound_allowances_positive_thicknesses_and_clearances() {
    use MechanicalDimension as D;
    for (field, expected) in [
        (D::OpeningAllowance, (-1.0, Some(1.0), 0.1)),
        (D::PlateThickness, (0.001, Some(MAX_COORDINATE_MM), 0.1)),
        (D::Clearance, (0.0, Some(MAX_COORDINATE_MM), 0.1)),
    ] {
        assert_eq!(dimension_range(field), expected);
    }
}

#[test]
fn patches_report_their_variant_name_as_the_field_id() {
    assert_eq!(MechanicalSettingsPatch::Enable.field_id(), "Enable");
    assert_eq!(
        MechanicalSettingsPatch::Battery(BatteryChange::SetEnabled(true)).field_id(),
        "Battery.SetEnabled"
    );
}
