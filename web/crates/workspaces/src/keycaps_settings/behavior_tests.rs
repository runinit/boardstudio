use super::*;

#[test]
fn profile_and_mount_choices_round_trip_and_unknown_values_clear_the_setting() {
    for profile in [
        KeycapProfile::Cherry,
        KeycapProfile::Oem,
        KeycapProfile::Dcs,
        KeycapProfile::Dsa,
        KeycapProfile::Sa,
        KeycapProfile::HiPro,
        KeycapProfile::G20,
        KeycapProfile::Choc,
    ] {
        let text = profile_str(Some(profile));
        assert_eq!(parse_profile(&text), Some(profile), "{text}");
    }
    for mount in [
        KeycapMount::Mx,
        KeycapMount::ChocV1,
        KeycapMount::ChocV2,
        KeycapMount::Alps,
    ] {
        let text = mount_str(Some(mount));
        assert_eq!(parse_mount(&text), Some(mount), "{text}");
    }
    assert_eq!(profile_str(None), "");
    assert_eq!(mount_str(None), "");
    assert_eq!(parse_profile(""), None);
    assert_eq!(parse_mount("vulcan"), None);
}
