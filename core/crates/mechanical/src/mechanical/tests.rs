#[path = "tests/body_ir_inventory.rs"]
mod body_ir_inventory;
#[path = "tests/clearance_tests.rs"]
mod clearance_tests;
#[path = "tests/cross_section.rs"]
mod cross_section;
#[path = "tests/cutouts.rs"]
mod cutouts;
#[path = "tests/datums_tests.rs"]
mod datums_tests;
#[path = "tests/dfm_tests.rs"]
mod dfm_tests;
#[path = "tests/gasket_motion_tests.rs"]
mod gasket_motion_tests;
#[path = "tests/gasket_tests.rs"]
mod gasket_tests;
#[path = "tests/inputs_tests.rs"]
mod inputs_tests;
#[path = "tests/part_geometry.rs"]
mod part_geometry;
#[path = "tests/stack.rs"]
mod stack;
#[path = "tests/switch_fits.rs"]
mod switch_fits;
#[path = "tests/usb_prepared_passage_tests.rs"]
mod usb_prepared_passage_tests;

use super::*;

#[path = "tests/placement.rs"]
mod placement;

fn stock(outer: crate::model::ExactRing, z_max: f64) -> crate::model::BodyOp {
    crate::model::BodyOp::Extrude {
        id: "stock".into(),
        outer,
        holes: vec![],
        z_min: 0.0,
        z_max,
        semantic: None,
    }
}
