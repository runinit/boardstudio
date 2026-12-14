//! Wave 1A: bundled MCU socket datum and universal contact groups.
//!
//! Inverts the Wave 0 baseline (`6.6 mm = 5.0 mm socket + 1.6 mm PCB`): the
//! footprint now carries only the PCB origin offset (1.6 mm, 0.0 mm with
//! `reverse_mount`), while the resolved `SocketKind` standoff applies
//! downstream in `ResolvedPartMount` so STEP and USB datums agree. Explicit
//! `mcu_3dmodel_xyz_offset` still wins. Parametric `SocketLayout` declares the
//! exact mounting rows, excluding jumper vias and chevrons unless their extra
//! pads are opted in.

use crate::common::qualification::{
    footprint, generator, near, numbers_in_field, part, render, xyz,
};
use boardstudio_footprints::{
    bundled,
    registry::socket_layout,
    sexpr::{self, Expr},
    types::{Side, Vec2},
};
use serde_json::json;
use std::collections::BTreeMap;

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
            near(
                group.pitch_mm,
                2.54,
                &format!("{source} {} pitch", group.id),
            );
            near(
                group.orientation_deg,
                90.0,
                &format!("{source} {} orientation", group.id),
            );
            for (row, at) in group.positions.iter().enumerate() {
                #[allow(clippy::cast_precision_loss)]
                let expected_y = -12.7 + (row as f64) * 2.54;
                near(at.x, x, &format!("{source} {} row {row} X", group.id));
                near(
                    at.y,
                    expected_y,
                    &format!("{source} {} row {row} Y", group.id),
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
        // Reversible builds keep the same mounting rows (vias excluded).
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
    }
}

#[test]
fn wave1_mcu_extra_pins_opt_in_as_an_optional_group() {
    // Nice!Nano: three extras on one side, five when reversible mirrors them.
    let plain = socket_layout(
        "ceoloide/mcu_nice_nano",
        &layout_params(json!({"side": "F", "include_extra_pins": true})),
    )
    .unwrap();
    plain.validate().unwrap();
    assert_eq!(plain.groups.len(), 3);
    assert_eq!(plain.groups[2].id, "extra");
    assert_eq!(plain.groups[2].populated_count, 3);
    assert_eq!(
        plain.groups[2].requirement,
        boardstudio_contracts::SocketRequirement::Optional
    );
    let mirrored = socket_layout(
        "ceoloide/mcu_nice_nano",
        &layout_params(
            json!({"side": "F", "reversible": true, "only_required_jumpers": true, "include_extra_pins": true}),
        ),
    )
    .unwrap();
    mirrored.validate().unwrap();
    assert_eq!(mirrored.groups[2].populated_count, 5);
    // Reversible without `only_required_jumpers` renders no extras.
    let none = socket_layout(
        "ceoloide/mcu_nice_nano",
        &layout_params(json!({"side": "F", "reversible": true, "include_extra_pins": true})),
    )
    .unwrap();
    assert_eq!(none.groups.len(), 2);

    // SuperMini: three extras, four with a central gap when mirrored.
    let mini = socket_layout(
        "ceoloide/mcu_supermini_nrf52840",
        &layout_params(json!({"side": "F", "include_extra_pins": true})),
    )
    .unwrap();
    mini.validate().unwrap();
    assert_eq!(mini.groups[2].populated_count, 3);
    let mini_mirrored = socket_layout(
        "ceoloide/mcu_supermini_nrf52840",
        &layout_params(
            json!({"side": "F", "reversible": true, "only_required_jumpers": true, "include_extra_pins": true}),
        ),
    )
    .unwrap();
    mini_mirrored.validate().unwrap();
    assert_eq!(mini_mirrored.groups[2].populated_count, 4);
    let xs: Vec<f64> = mini_mirrored.groups[2]
        .positions
        .iter()
        .map(|at| at.x)
        .collect();
    let mut gaps: Vec<f64> = xs
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .collect();
    gaps.sort_by(f64::total_cmp);
    assert!(
        gaps.last().is_some_and(|gap| *gap > 2.54 * 1.5),
        "mirrored SuperMini extras split on a central gap: {xs:?}"
    );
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
