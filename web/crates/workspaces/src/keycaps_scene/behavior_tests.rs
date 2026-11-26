use super::*;

#[test]
fn legend_text_flips_to_dark_on_light_keycaps_and_defaults_to_white() {
    for (colour, expected) in [
        ("#ffffff", "#182331"),
        ("#e8e4dc", "#182331"),
        ("#000000", "#ffffff"),
        ("#202630", "#ffffff"),
        ("not-a-colour", "#ffffff"),
        ("", "#ffffff"),
    ] {
        assert_eq!(foreground_color(colour), expected, "{colour:?}");
    }
}
