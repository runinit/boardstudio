//! Projected `#handleRail` placement: view-only position math for the HTML rail.

/// Left/top CSS coordinates, shelf direction, and maximum shelf width. Missing
/// placement keeps the entire rail hidden and inert.
pub(super) fn compute_handle_rail_placement(
    anchor: Option<(f64, f64)>,
    (width, height): (f64, f64),
    dock_clearance: f64,
    (base_width, rail_height): (f64, f64),
    shelf_width: f64,
) -> Option<(f64, f64, bool, f64)> {
    const MARGIN: f64 = 8.0;
    let (x, y) = anchor?;
    let max_top = height - dock_clearance - rail_height;
    if !(0.0..=width).contains(&x)
        || !(0.0..=height).contains(&y)
        || width < base_width + 2.0 * MARGIN
        || max_top < MARGIN
    {
        return None;
    }
    let right = (x - MARGIN).clamp(MARGIN, width - MARGIN - base_width);
    let left = (x + MARGIN).clamp(MARGIN + base_width, width - MARGIN);
    let right_room = width - MARGIN - right - base_width;
    let left_room = left - MARGIN - base_width;
    let opens_left = right_room < shelf_width && left_room > right_room;
    let top = (y - rail_height - MARGIN).clamp(MARGIN, max_top);
    let (edge, room) = if opens_left {
        (left, left_room)
    } else {
        (right, right_room)
    };
    Some((edge, top, opens_left, room))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projected_rail_stays_inside_stage_and_above_dock() {
        let place = |anchor| {
            compute_handle_rail_placement(anchor, (500.0, 300.0), 64.0, (70.0, 24.0), 90.0)
        };
        assert_eq!(
            place(Some((140.0, 80.0))),
            Some((132.0, 48.0, false, 290.0))
        );
        let (edge, top, opens_left, room) = place(Some((490.0, 298.0))).expect("visible anchor");
        assert!(opens_left);
        assert!(edge <= 492.0);
        assert!(room >= 90.0);
        assert_eq!(top + 24.0, 300.0 - 64.0);
        assert_eq!(place(Some((20.0, 0.0))).map(|(_, y, _, _)| y), Some(8.0));
        for anchor in [
            None,
            Some((-0.5, 20.0)),
            Some((500.5, 20.0)),
            Some((20.0, 300.5)),
        ] {
            assert!(place(anchor).is_none(), "{anchor:?}");
        }
    }
}
