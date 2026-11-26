use super::*;

#[test]
fn back_side_boards_mirror_the_copper_side_prefix_only() {
    for (layer, side, expected) in [
        ("F.Cu", Side::Back, "B.Cu"),
        ("B.SilkS", Side::Back, "F.SilkS"),
        ("Edge.Cuts", Side::Back, "Edge.Cuts"),
        ("F.Cu", Side::Front, "F.Cu"),
        ("B.Cu", Side::Front, "B.Cu"),
    ] {
        assert_eq!(resolve_board_layer(layer, &side), expected, "{layer}");
    }
}
