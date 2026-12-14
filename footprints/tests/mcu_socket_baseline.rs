//! Wave 0 baseline: bundled MCU socket stack vs mechanical datum.
//!
//! Pins the current hardcoded 5 mm socket stack in both bundled MCU generators
//! and the 2x12 ProMicro pin rows at X +/-7.62 mm with no parametric
//! `SocketLayout`. The mechanical resolver defaults an unset socket to 0.0 mm
//! (see `mechanical-base/src/mechanical/ports/tests.rs`), so the rendered STEP
//! body sits up to 5 mm above the resolved USB datum. Wave 1
//! (`ResolvedPartMount` + `SocketLayout`) inverts these to assert a unified
//! datum and parametric contact groups.

use crate::common::qualification::{footprint, generator, near, numbers_in_field, part, render, xyz};
use boardstudio_footprints::{
    bundled,
    sexpr::{self, Expr},
    types::{Side, Vec2},
};
use serde_json::json;

fn model_offset(source: &str, parameters: serde_json::Value) -> [f64; 3] {
    let generator = generator(source, parameters);
    let forms = render(
        "definition",
        &generator,
        Some(&part(
            "p1",
            "U1",
            Side::Front,
            Vec2 { x: 0.0, y: 0.0 },
            0.0,
        )),
    )
    .unwrap_or_else(|error| panic!("{source}: {error}"));
    let root = footprint(&forms);
    let models: Vec<&[Expr]> = sexpr::children(root, "model").collect();
    assert_eq!(models.len(), 1, "{source} carries one MCU model");
    xyz(models[0], "offset")
}

#[test]
fn wave0_bundled_mcu_models_hardcode_five_mm_socket_stack() {
    for source in [
        "ceoloide/mcu_nice_nano",
        "ceoloide/mcu_supermini_nrf52840",
    ] {
        // Default front mount: 5.0 mm socket + 1.6 mm PCB origin offset.
        let default = model_offset(source, json!({"side": "F"}));
        near(default[2], 6.6, &format!("{source} default model Z"));
        // `reverse_mount` drops the 1.6 mm PCB offset but keeps the 5.0 mm socket.
        let reversed = model_offset(
            source,
            json!({"side": "F", "reverse_mount": true}),
        );
        near(reversed[2], 5.0, &format!("{source} reverse-mount model Z"));
        near(
            default[2] - reversed[2],
            1.6,
            &format!("{source} PCB origin delta"),
        );
        // No socket parameter exists, so the 5.0 mm stack cannot follow the
        // mechanical `SocketKind` (Direct 0.0 / MillMaxLow 2.5 / PinHeader 5.0).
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
fn wave0_mcu_socket_rows_are_two_by_twelve_at_seven_point_six_two_mm() {
    for source in [
        "ceoloide/mcu_nice_nano",
        "ceoloide/mcu_supermini_nrf52840",
    ] {
        let generator = generator(source, json!({"side": "F"}));
        let forms = render(
            "definition",
            &generator,
            Some(&part(
                "p1",
                "U1",
                Side::Front,
                Vec2 { x: 0.0, y: 0.0 },
                0.0,
            )),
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
        rows.sort_by(|a, b| {
            a[1]
                .total_cmp(&b[1])
                .then_with(|| a[0].total_cmp(&b[0]))
        });
        // Two rows of twelve at X +/-7.62 mm, Y from -12.7 mm step 2.54 mm.
        assert_eq!(rows.len(), 24, "{source} socket pad count");
        for (index, row) in rows.iter().enumerate() {
            #[allow(clippy::cast_precision_loss)]
            let expected_y = -12.7 + ((index / 2) as f64) * 2.54;
            near(row[1], expected_y, &format!("{source} row {index} Y"));
        }
        // Default build excludes jumper vias (x +/-3.4) and optional extra pins.
        let vias = pads
            .iter()
            .map(|pad| numbers_in_field(pad, "at"))
            .filter(|at| (at[0].abs() - 3.4).abs() < 1e-9)
            .count();
        assert_eq!(vias, 0, "{source} default has no jumper vias");
    }
}
