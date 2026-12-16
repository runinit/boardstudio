//! Wave 1A: bundled MCU socket datum and universal contact groups.
//!
//! Inverts the Wave 0 baseline (`6.6 mm = 5.0 mm socket + 1.6 mm PCB`): the
//! footprint now carries only the PCB origin offset (1.6 mm, 0.0 mm with
//! `reverse_mount`), while the resolved `SocketKind` standoff applies
//! downstream in `ResolvedPartMount` so STEP and USB datums agree. Explicit
//! `mcu_3dmodel_xyz_offset` still wins. Parametric `SocketLayout` declares the
//! exact mounting rows in footprint-local Y-up with actual `pad-{index}` IDs,
//! excluding jumper vias and chevrons unless their extra pads are opted in.
//! Every ID and XY is proven against actual projected pads.

use crate::common::qualification::{
    footprint, generator, near, numbers_in_field, part, render, xyz,
};
use boardstudio_footprints::{
    bundled,
    geometry::geometry,
    registry::socket_layout,
    sexpr::{self, Expr},
    types::{Pad, Side, Vec2},
};
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet};

fn model_offset(source: &str, parameters: serde_json::Value) -> [f64; 3] {
    let generator = generator(source, parameters);
    let forms = render(
        "definition",
        &generator,
        Some(&part("p1", "U1", Side::Front, Vec2 { x: 0.0, y: 0.0 }, 0.0)),
    )
    .unwrap_or_else(|error| panic!("{source}: {error}"));
    let root = footprint(&forms);
    let models: Vec<&[Expr]> = sexpr::children(root, "model").collect();
    assert_eq!(models.len(), 1, "{source} carries one MCU model");
    xyz(models[0], "offset")
}

fn layout_params(value: serde_json::Value) -> BTreeMap<String, serde_json::Value> {
    serde_json::from_value(value).expect("layout parameters")
}

/// Actual projected pads (footprint-local Y-up, `pad-{index}` IDs) for one
/// rendered parameter set.
fn projected_pads(source: &str, parameters: serde_json::Value) -> Vec<Pad> {
    let generator = generator(source, parameters.clone());
    let forms = render(
        "definition",
        &generator,
        Some(&part("p1", "U1", Side::Front, Vec2 { x: 0.0, y: 0.0 }, 0.0)),
    )
    .unwrap_or_else(|error| panic!("{source} {parameters}: {error}"));
    geometry(&forms)
        .unwrap_or_else(|error| panic!("{source} {parameters}: {error}"))
        .pads
}

/// Prove every group ID and XY against the actual projected pads, with
/// negative decoys: via/chevron pads exist in the projection when reversible
/// but never join a group.
fn assert_layout_matches_projection(source: &str, parameters: serde_json::Value) {
    let label = format!("{source} {parameters}");
    let layout = socket_layout(source, &layout_params(parameters.clone()))
        .unwrap_or_else(|| panic!("{label} declares a socket layout"));
    layout.validate().unwrap();
    let pads = projected_pads(source, parameters.clone());
    let by_id: HashMap<&str, &Pad> = pads.iter().map(|pad| (pad.id.as_str(), pad)).collect();
    let mut layout_ids: HashSet<&str> = HashSet::new();
    for group in &layout.groups {
        assert_eq!(
            group.pad_ids.len(),
            group.positions.len(),
            "{label} {} pad IDs align with positions",
            group.id
        );
        assert_eq!(
            group.populated_count as usize,
            group.positions.len(),
            "{label} {} fully populated",
            group.id
        );
        for (index, (at, id)) in group.positions.iter().zip(group.pad_ids.iter()).enumerate() {
            assert!(
                layout_ids.insert(id.as_str()),
                "{label} {id} joins exactly one group"
            );
            let pad = by_id.get(id.as_str()).unwrap_or_else(|| {
                panic!(
                    "{label} {} position {index} {id} exists in projection",
                    group.id
                )
            });
            near(pad.at.x, at.x, &format!("{label} {} {id} X", group.id));
            near(pad.at.y, at.y, &format!("{label} {} {id} Y", group.id));
            assert!(
                pad.drill.is_some(),
                "{label} {} {id} is a plated through-hole",
                group.id
            );
        }
    }
    // Negative decoys: jumper vias (±3.4 mm X) and chevron/rectangular jumper
    // pads (inner-X SMD, |X| < 6.0 off the socket rows) exist in reversible
    // projections but never join a group.
    let params: BTreeMap<String, serde_json::Value> =
        serde_json::from_value(parameters.clone()).expect("decoy parameters");
    let reversible = params
        .get("reversible")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let only_required = params
        .get("only_required_jumpers")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let extras = params
        .get("include_extra_pins")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let expect_extra_group = extras && (!reversible || only_required);
    assert_eq!(
        layout.groups.len(),
        if expect_extra_group { 3 } else { 2 },
        "{label} contact group count"
    );
    if expect_extra_group {
        let extra = &layout.groups[2];
        assert_eq!(extra.id, "extra", "{label} optional group ID");
        assert_eq!(
            extra.requirement,
            boardstudio_contracts::SocketRequirement::Optional,
            "{label} optional group requirement"
        );
        assert!(
            extra.positions.windows(2).all(|pair| pair[0].x < pair[1].x),
            "{label} optional group positions sorted by X: {:?}",
            extra.positions
        );
    }
    for pad in pads
        .iter()
        .filter(|pad| pad.drill.is_some() && (pad.at.x.abs() - 3.4).abs() > 1e-6)
    {
        assert!(
            layout_ids.contains(pad.id.as_str()),
            "{label} projected THT {} joins a contact group",
            pad.id
        );
    }
    let via_ids: Vec<&str> = pads
        .iter()
        .filter(|pad| (pad.at.x.abs() - 3.4).abs() < 1e-6)
        .map(|pad| pad.id.as_str())
        .collect();
    let jumper_ids: Vec<&str> = pads
        .iter()
        .filter(|pad| {
            pad.drill.is_none() && pad.at.x.abs() < 6.0 && (pad.at.x.abs() - 7.62).abs() > 1e-6
        })
        .map(|pad| pad.id.as_str())
        .collect();
    if reversible {
        assert!(
            !via_ids.is_empty(),
            "{label} reversible projection carries jumper vias"
        );
        assert!(
            !jumper_ids.is_empty(),
            "{label} reversible projection carries jumper pads"
        );
    } else {
        assert!(
            via_ids.is_empty(),
            "{label} non-reversible projection has no jumper vias"
        );
        assert!(
            jumper_ids.is_empty(),
            "{label} non-reversible projection has no jumper pads"
        );
    }
    for decoy in via_ids.iter().chain(jumper_ids.iter()) {
        assert!(
            !layout_ids.contains(decoy),
            "{label} decoy {decoy} stays out of all groups"
        );
    }
    // No group position coincides with a decoy XY.
    let decoy_points: Vec<Vec2> = pads
        .iter()
        .filter(|pad| via_ids.contains(&pad.id.as_str()) || jumper_ids.contains(&pad.id.as_str()))
        .map(|pad| pad.at)
        .collect();
    for group in &layout.groups {
        for at in &group.positions {
            assert!(
                decoy_points.iter().all(|decoy| {
                    (decoy.x - at.x).abs() > 1e-6 || (decoy.y - at.y).abs() > 1e-6
                }),
                "{label} {} position ({}, {}) is not a decoy",
                group.id,
                at.x,
                at.y
            );
        }
    }
}

#[test]
fn wave1_bundled_mcu_models_carry_only_the_pcb_origin_offset() {
    for source in ["ceoloide/mcu_nice_nano", "ceoloide/mcu_supermini_nrf52840"] {
        // Unified datum: PCB origin only; the socket standoff resolves in
        // `ResolvedPartMount`, not in the footprint.
        let default = model_offset(source, json!({"side": "F"}));
        near(default[2], 1.6, &format!("{source} default model Z"));
        let reversed = model_offset(source, json!({"side": "F", "reverse_mount": true}));
        near(reversed[2], 0.0, &format!("{source} reverse-mount model Z"));
        near(
            default[2] - reversed[2],
            1.6,
            &format!("{source} PCB origin delta"),
        );
        // Explicit model transforms still win over the PCB default.
        let explicit = model_offset(
            source,
            json!({"side": "F", "mcu_3dmodel_xyz_offset": [1.0, 2.0, 3.0]}),
        );
        near(explicit[0], 1.0, &format!("{source} explicit X"));
        near(explicit[1], 2.0, &format!("{source} explicit Y"));
        near(explicit[2], 3.0, &format!("{source} explicit Z"));
        // The footprint stays socket-agnostic (no socket parameter); the
        // mechanical mount supplies the standoff downstream.
        let names: Vec<String> = bundled()
            .parameters(source)
            .unwrap()
            .into_iter()
            .map(|parameter| parameter.name)
            .collect();
        assert!(
            !names.iter().any(|name| name.contains("socket")),
            "{source} declares no socket parameter: {names:?}"
        );
    }
}

#[test]
fn wave1_mcu_socket_layouts_declare_exact_contact_groups() {
    for source in [
        "ceoloide/mcu_nice_nano",
        "ceoloide/mcu_supermini_nrf52840",
        "ceoloide/mcu_promicro",
    ] {
        let layout = socket_layout(source, &layout_params(json!({"side": "F"})))
            .unwrap_or_else(|| panic!("{source} declares a socket layout"));
        layout.validate().unwrap();
        assert_eq!(layout.groups.len(), 2, "{source} default group count");
        for (group, x) in layout.groups.iter().zip([-7.62, 7.62]) {
            assert_eq!(group.populated_count, 12, "{source} {} count", group.id);
            assert_eq!(group.positions.len(), 12, "{source} {} positions", group.id);
            assert_eq!(group.pad_ids.len(), 12, "{source} {} pad IDs", group.id);
            near(
                group.pitch_mm,
                2.54,
                &format!("{source} {} pitch", group.id),
            );
            // Emission order runs toward -Y in footprint-local Y-up.
            near(
                group.orientation_deg,
                -90.0,
                &format!("{source} {} orientation", group.id),
            );
            for (row, (at, id)) in group.positions.iter().zip(group.pad_ids.iter()).enumerate() {
                #[allow(clippy::cast_precision_loss)]
                let expected_y = 12.7 - (row as f64) * 2.54;
                near(at.x, x, &format!("{source} {} row {row} X", group.id));
                near(
                    at.y,
                    expected_y,
                    &format!("{source} {} row {row} Y", group.id),
                );
                // Default builds emit no jumpers: left rows take even IDs,
                // right rows take odd IDs in row order.
                let side_offset = if x < 0.0 { 0 } else { 1 };
                assert_eq!(
                    *id,
                    format!("pad-{}", row * 2 + side_offset),
                    "{source} {} row {row} ID",
                    group.id
                );
            }
            // Jumper vias (±3.4 mm) and chevrons never join a group.
            assert!(
                group
                    .positions
                    .iter()
                    .all(|at| { (at.x.abs() - 3.4).abs() > 1e-6 && at.x.abs() > 5.0 }),
                "{source} {} excludes jumper geometry",
                group.id
            );
        }
        // Reversible builds keep the same mounting rows (vias excluded) but
        // shift pad indices past the jumper pads.
        let reversible = socket_layout(
            source,
            &layout_params(json!({"side": "F", "reversible": true})),
        )
        .unwrap_or_else(|| panic!("{source} reversible layout"));
        reversible.validate().unwrap();
        assert_eq!(
            reversible.groups.len(),
            2,
            "{source} reversible stays two rows"
        );
        for group in &reversible.groups {
            assert_eq!(
                group.pad_ids.len(),
                12,
                "{source} {} reversible IDs",
                group.id
            );
            near(
                group.orientation_deg,
                -90.0,
                &format!("{source} {} reversible orientation", group.id),
            );
            for (row, (at, id)) in group.positions.iter().zip(group.pad_ids.iter()).enumerate() {
                #[allow(clippy::cast_precision_loss)]
                let expected_y = 12.7 - (row as f64) * 2.54;
                near(
                    at.y,
                    expected_y,
                    &format!("{source} {} reversible row {row} Y", group.id),
                );
                // Full reversible builds emit 12 pads per row (2 sockets + 10
                // jumper pads), so row bases stride by 12.
                let side_offset = if at.x < 0.0 { 0 } else { 1 };
                assert_eq!(
                    *id,
                    format!("pad-{}", row * 12 + side_offset),
                    "{source} {} reversible row {row} ID",
                    group.id
                );
            }
        }
    }
    // Rendered projections prove the default and reversible IDs/XY.
    for source in ["ceoloide/mcu_nice_nano", "ceoloide/mcu_supermini_nrf52840"] {
        assert_layout_matches_projection(source, json!({"side": "F"}));
        assert_layout_matches_projection(source, json!({"side": "F", "reversible": true}));
        assert_layout_matches_projection(
            source,
            json!({"side": "F", "reversible": true, "only_required_jumpers": true}),
        );
    }
}

#[test]
fn wave1_mcu_extra_pins_opt_in_as_an_optional_group() {
    let nano = "ceoloide/mcu_nice_nano";
    let mini = "ceoloide/mcu_supermini_nrf52840";
    let plain = json!({"side": "F", "include_extra_pins": true});
    let mirrored = json!({"side": "F", "reversible": true, "only_required_jumpers": true, "include_extra_pins": true});
    let full = json!({"side": "F", "reversible": true, "include_extra_pins": true});

    // Pin the independent drawing coordinates and IDs: copper and layout now
    // share emission order. Plain builds have 24 preceding pads, mirrored
    // builds have another 40 jumper pads. Positions are sorted by X.
    let check = |source: &str, params: &serde_json::Value, y: f64, xs: &[f64], ids: &[&str]| {
        let layout = socket_layout(source, &layout_params(params.clone())).unwrap();
        layout.validate().unwrap();
        assert_eq!(layout.groups.len(), 3, "{source} {params}");
        let extra = &layout.groups[2];
        assert_eq!(extra.id, "extra");
        assert_eq!(
            extra.requirement,
            boardstudio_contracts::SocketRequirement::Optional
        );
        assert_eq!(extra.populated_count as usize, xs.len());
        assert_eq!(extra.pad_ids.len(), xs.len());
        assert_eq!(extra.pad_ids, ids, "{source} {params}");
        for at in &extra.positions {
            near(at.y, y, &format!("{source} {params} extra Y"));
        }
        let actual: Vec<_> = extra.positions.iter().map(|at| at.x).collect();
        assert_eq!(actual, xs, "{source} {params} extra X");
        actual
    };
    check(
        nano,
        &plain,
        -10.16,
        &[-5.08, -2.54, 0.0],
        &["pad-24", "pad-25", "pad-26"],
    );
    check(
        nano,
        &mirrored,
        -10.16,
        &[-5.08, -2.54, 0.0, 2.54, 5.08],
        &["pad-67", "pad-68", "pad-66", "pad-65", "pad-64"],
    );
    // Reversible without only_required_jumpers renders no extras.
    let none = socket_layout(nano, &layout_params(full.clone())).unwrap();
    assert_eq!(none.groups.len(), 2);

    // SuperMini: three extras, four with a central gap when mirrored.
    let mini_y = -(-13.2548 + 25.4);
    let plain_inverted = json!({"side": "B", "include_extra_pins": true});
    let mirrored_reverse = json!({
        "side": "F",
        "reverse_mount": true,
        "reversible": true,
        "only_required_jumpers": true,
        "include_extra_pins": true,
    });
    check(
        mini,
        &plain,
        mini_y,
        &[-4.54, -2.0, 0.54],
        &["pad-24", "pad-25", "pad-26"],
    );
    check(
        mini,
        &plain_inverted,
        mini_y,
        &[-0.54, 2.0, 4.54],
        &["pad-26", "pad-25", "pad-24"],
    );
    let xs = check(
        mini,
        &mirrored,
        mini_y,
        &[-4.54, -2.0, 2.0, 4.54],
        &["pad-66", "pad-67", "pad-65", "pad-64"],
    );
    check(
        mini,
        &mirrored_reverse,
        mini_y,
        &[-4.54, -2.0, 2.0, 4.54],
        &["pad-64", "pad-65", "pad-67", "pad-66"],
    );
    let mut gaps: Vec<f64> = xs
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .collect();
    gaps.sort_by(f64::total_cmp);
    assert!(
        gaps.last().is_some_and(|gap| *gap > 2.54 * 1.5),
        "mirrored SuperMini extras split on a central gap: {xs:?}"
    );
    // Rendered projections prove the extra IDs/XY, including the empty
    // reversible build with no extras to match.
    for parameters in [plain, mirrored, full] {
        assert_layout_matches_projection(nano, parameters.clone());
        assert_layout_matches_projection(mini, parameters);
    }
    for parameters in [plain_inverted, mirrored_reverse] {
        assert_layout_matches_projection(mini, parameters);
    }
}

#[test]
fn wave1_mcu_socket_ids_match_projected_pads_across_sides_and_mounts() {
    // Full option matrix: side F/B, reverse-mount on/off, reversible and
    // jumper scope, extras on/off. Each layout ID/XY must hit its projected
    // pad; decoys prove vias/chevrons and unpopulated alternatives stay out.
    for source in ["ceoloide/mcu_nice_nano", "ceoloide/mcu_supermini_nrf52840"] {
        for side in ["F", "B"] {
            for reverse_mount in [false, true] {
                for reversible in [false, true] {
                    for only_required in [false, true] {
                        for extras in [false, true] {
                            let parameters = json!({
                                "side": side,
                                "reverse_mount": reverse_mount,
                                "reversible": reversible,
                                "only_required_jumpers": only_required,
                                "include_extra_pins": extras,
                            });
                            assert_layout_matches_projection(source, parameters);
                        }
                    }
                }
            }
        }
    }
    // The legacy shared source is not renderable, but its rows share the
    // ProMicro body byte-identically: prove its IDs/XY against the Nice!Nano
    // projection with extras disabled under the same jumper flags.
    for reversible in [false, true] {
        for only_required in [false, true] {
            let parameters = json!({
                "side": "F",
                "reversible": reversible,
                "only_required_jumpers": only_required,
            });
            let layout =
                socket_layout("ceoloide/mcu_promicro", &layout_params(parameters.clone())).unwrap();
            layout.validate().unwrap();
            let pads = projected_pads("ceoloide/mcu_nice_nano", parameters.clone());
            let by_id: HashMap<&str, &Pad> =
                pads.iter().map(|pad| (pad.id.as_str(), pad)).collect();
            for group in &layout.groups {
                for (at, id) in group.positions.iter().zip(group.pad_ids.iter()) {
                    let pad = by_id.get(id.as_str()).unwrap_or_else(|| {
                        panic!("promicro {parameters} {id} exists in shared projection")
                    });
                    near(pad.at.x, at.x, &format!("promicro {parameters} {id} X"));
                    near(pad.at.y, at.y, &format!("promicro {parameters} {id} Y"));
                }
            }
        }
    }
}

#[test]
fn wave1_mcu_socket_rows_still_render_two_by_twelve_at_seven_point_six_two_mm() {
    // Rendered copper is unchanged: two plated rows at X ±7.62 mm, Y from
    // -12.7 mm step 2.54 mm, with no jumper vias by default.
    for source in ["ceoloide/mcu_nice_nano", "ceoloide/mcu_supermini_nrf52840"] {
        let generator = generator(source, json!({"side": "F"}));
        let forms = render(
            "definition",
            &generator,
            Some(&part("p1", "U1", Side::Front, Vec2 { x: 0.0, y: 0.0 }, 0.0)),
        )
        .unwrap_or_else(|error| panic!("{source}: {error}"));
        let root = footprint(&forms);
        let pads: Vec<&[Expr]> = sexpr::children(root, "pad").collect();
        let mut rows: Vec<[f64; 2]> = pads
            .iter()
            .map(|pad| {
                let at = numbers_in_field(pad, "at");
                [at[0], at[1]]
            })
            .filter(|at| (at[0].abs() - 7.62).abs() < 1e-9)
            .collect();
        rows.sort_by(|a, b| a[1].total_cmp(&b[1]).then_with(|| a[0].total_cmp(&b[0])));
        assert_eq!(rows.len(), 24, "{source} socket pad count");
        for (index, row) in rows.iter().enumerate() {
            #[allow(clippy::cast_precision_loss)]
            let expected_y = -12.7 + ((index / 2) as f64) * 2.54;
            near(row[1], expected_y, &format!("{source} row {index} Y"));
        }
        let vias = pads
            .iter()
            .map(|pad| numbers_in_field(pad, "at"))
            .filter(|at| (at[0].abs() - 3.4).abs() < 1e-9)
            .count();
        assert_eq!(vias, 0, "{source} default has no jumper vias");
    }
}
