#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct StackLayerInput {
    id: String,
    z: f32,
    thickness: f32,
}

/// Test-only single-shot lookup; production paths precompute ranks once per
/// scene build/patch and use `stack_index_with_ranks` instead.
#[cfg(test)]
fn stack_index(stack: &[StackLayerInput], id: &str) -> i32 {
    stack_index_with_ranks(&precompute_stack_ranks(stack), id)
}

/// Height ranks for every stack layer, computed once per scene build/patch so
/// per-object explode lookups stay O(1) instead of re-sorting heights per body.
fn precompute_stack_ranks(stack: &[StackLayerInput]) -> std::collections::HashMap<String, i32> {
    let mut heights = stack
        .iter()
        .map(|layer| layer.z + layer.thickness / 2.)
        .collect::<Vec<_>>();
    heights.sort_by(|a, b| b.total_cmp(a));
    heights.dedup_by(|a, b| (*a - *b).abs() < 0.001);
    stack
        .iter()
        .map(|layer| {
            let center = layer.z + layer.thickness / 2.;
            let rank = heights
                .iter()
                .filter(|height| **height > center + 0.001)
                .count() as i32;
            (layer.id.clone(), rank)
        })
        .collect()
}

fn stack_index_with_ranks(ranks: &std::collections::HashMap<String, i32>, id: &str) -> i32 {
    ranks.get(id).copied().unwrap_or(-1)
}

fn explode_offset(index: i32) -> f32 {
    if index <= 0 {
        0.0
    } else {
        -(index as f32) * 12.0
    }
}

fn explosion_group_rank(group: &str) -> Option<i32> {
    match group {
        "top-shell" => Some(0),
        "upper-gasket" => Some(1),
        "plate" => Some(2),
        "pcb" => Some(3),
        "lower-gasket" => Some(4),
        "bottom-shell" => Some(5),
        _ => None,
    }
}

/// Test-only single-shot lookup; production paths precompute ranks once per
/// scene build/patch and use `body_explode_offset_with_ranks` instead.
#[cfg(test)]
fn body_explode_offset(stack: &[StackLayerInput], id: &str, explosion_group: Option<&str>) -> f32 {
    body_explode_offset_with_ranks(&precompute_stack_ranks(stack), id, explosion_group)
}

fn body_explode_offset_with_ranks(
    ranks: &std::collections::HashMap<String, i32>,
    id: &str,
    explosion_group: Option<&str>,
) -> f32 {
    let idx = stack_index_with_ranks(ranks, id);
    if idx >= 0 {
        return explode_offset(idx);
    }
    if let Some(rank) = explosion_group.and_then(explosion_group_rank) {
        return explode_offset(rank);
    }
    0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exploded_stack_increases_adjacent_clearances() {
        let stack = [
            ("plate", 5.0, 1.5),
            ("plate-foam", 0.0, 3.0),
            ("pcb", -1.6, 1.6),
            ("bottom-foam", -3.6, 2.0),
            ("battery", -9.6, 6.0),
            ("bottom", -12.6, 3.0),
        ]
        .map(|(id, z, thickness)| StackLayerInput {
            id: id.into(),
            z,
            thickness,
        });

        let offsets: Vec<_> = stack
            .iter()
            .map(|layer| explode_offset(stack_index(&stack, &layer.id)))
            .collect();
        for index in 0..stack.len() - 1 {
            let assembled = stack[index].z - (stack[index + 1].z + stack[index + 1].thickness);
            let exploded = stack[index].z + offsets[index]
                - (stack[index + 1].z + offsets[index + 1] + stack[index + 1].thickness);
            assert!(exploded > assembled);
            assert!(exploded > 0.0);
        }
        for (offset, expected) in offsets.iter().zip([0.0, -12.0, -24.0, -36.0, -48.0, -60.0]) {
            assert!((offset - expected).abs() < 1e-5);
        }
        assert_eq!(explode_offset(-1), 0.0);
    }

    #[test]
    fn stack_index_ranks_by_height_and_handles_ties_and_unknown_layers() {
        let stack = [
            ("lower", -5.0, 2.0),
            ("same", 1.0, 2.0),
            ("target", -1.0, 2.0),
            ("upper", 5.0, 2.0),
            ("same-height", 1.0, 2.0),
        ]
        .map(|(id, z, thickness)| StackLayerInput {
            id: id.into(),
            z,
            thickness,
        });

        assert_eq!(stack_index(&stack, "upper"), 0);
        assert_eq!(stack_index(&stack, "same"), 1);
        assert_eq!(stack_index(&stack, "same-height"), 1);
        assert_eq!(stack_index(&stack, "target"), 2);
        assert_eq!(stack_index(&stack, "lower"), 3);
        assert_eq!(stack_index(&stack, "missing"), -1);
    }

    #[test]
    fn explicit_explosion_group_separates_lower_gasket_and_sandwich_pcb() {
        let stack = [
            ("layer:bezel", 5.0, 3.0),
            ("plate", 3.5, 1.5),
            ("pcb", -1.6, 1.6),
            ("layer:mid", -4.6, 8.1),
            ("bottom", -7.6, 3.0),
        ]
        .map(|(id, z, thickness)| StackLayerInput {
            id: id.into(),
            z,
            thickness,
        });

        let top = body_explode_offset(&stack, "layer:bezel", Some("top-shell"));
        let upper_gasket = body_explode_offset(&stack, "gasket:0:upper", Some("upper-gasket"));
        let plate = body_explode_offset(&stack, "plate", Some("plate"));
        let pcb = body_explode_offset(&stack, "pcb", Some("pcb"));
        let lower_gasket = body_explode_offset(&stack, "gasket:0:lower", Some("lower-gasket"));
        let bottom = body_explode_offset(&stack, "bottom", Some("bottom-shell"));

        assert_eq!(top, 0.0);
        assert!(upper_gasket < top);
        assert!(lower_gasket < upper_gasket);
        assert!(lower_gasket < plate);
        assert!(lower_gasket < pcb);
        assert!(pcb < plate);
        assert!(bottom <= lower_gasket);
    }
}

/// Section slider positions use assembled geometry bounds, independent of camera fit.
fn section_location(
    low: [f32; 3],
    high: [f32; 3],
    plane: &str,
    position: f32,
) -> ([f32; 4], [f32; 3]) {
    let axis = match plane {
        "XY" => 2,
        "XZ" => 1,
        _ => 0,
    };
    let mut center = std::array::from_fn(|index| (low[index] + high[index]) / 2.);
    center[axis] += (high[axis] - low[axis]) * position.clamp(-100., 100.) / 200.;
    let mut equation = [0.; 4];
    equation[axis] = 1.;
    equation[3] = center[axis];
    (equation, center)
}

#[cfg(test)]
mod section_tests {
    use super::*;

    #[test]
    fn section_planes_move_across_their_own_axis_and_clamp_to_bounds() {
        let low = [-10., -20., -3.];
        let high = [30., 40., 7.];
        assert_eq!(
            section_location(low, high, "YZ", 0.),
            ([1., 0., 0., 10.], [10., 10., 2.])
        );
        assert_eq!(
            section_location(low, high, "XZ", -100.),
            ([0., 1., 0., -20.], [10., -20., 2.])
        );
        assert_eq!(
            section_location(low, high, "XY", 200.),
            ([0., 0., 1., 7.], [10., 10., 7.])
        );
        assert_eq!(section_location(low, high, "XY", 50.).0[3], 4.5);
    }
}
