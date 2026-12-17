//! Shared runtime fixtures and detached task support for web tests, folded from
//! the former `boardstudio-web-test-runtime` crate. Cross-target: native
//! `VirtualDom` tests and mounted browser tests share these helpers. The
//! detached queue itself lives in `crate::platform`: the wasm backend spawns
//! for real while the native backend queues for `platform::poll_detached`.
pub mod builders;
pub mod in_process_support;
pub mod layout_fixtures;
pub mod project_name_test_support;
#[path = "../source_pcb_test_fixture.rs"]
pub mod source_pcb_test_fixture;

pub use builders::{
    SWITCH_DEFINITION, TestDoc, block_on, default_mech_config, empty_scene, flush_vdom,
    open_in_core, open_with_matrices, settle_vdom, single_cell_matrix,
};

/// Module re-exports preserved from `boardstudio-web-test-runtime`.
pub use crate::{gate_driver, runtime};

pub fn new_native_runtime() -> std::rc::Rc<crate::runtime::Runtime> {
    crate::runtime::Runtime::new()
        .unwrap_or_else(|error| panic!("native runtime fixture initializes: {error}"))
}

#[cfg(test)]
pub(crate) mod socket {
    use boardstudio_model::model::{
        DecodedSocketSpec, FEMALE_CONTACT_MM, McuPinPreset, SocketHardwareOwner, Vec2,
    };

    pub fn contacts() -> Vec<Vec2> {
        vec![Vec2 { x: -7.62, y: 12.7 }, Vec2 { x: -7.62, y: 10.16 }]
    }

    /// Axis housing as an oriented CCW quad plus its `(z0, height)` span.
    pub fn housing_quad() -> (Vec<Vec2>, (f64, f64)) {
        let min = Vec2 { x: -8.89, y: 8.89 };
        let max = Vec2 { x: -6.35, y: 13.97 };
        (
            vec![
                min,
                Vec2 { x: max.x, y: min.y },
                max,
                Vec2 { x: min.x, y: max.y },
            ],
            (0.0, 1.8),
        )
    }

    pub fn pcb_spec(tails: (f64, f64)) -> String {
        let (quad, span) = housing_quad();
        DecodedSocketSpec {
            owner: SocketHardwareOwner::Pcb,
            pin_style: None,
            quads: vec![quad],
            quad_spans: vec![span],
            contacts: contacts(),
            contact_size_mm: FEMALE_CONTACT_MM,
            pin_span: Some(tails),
        }
        .encode_spec()
        .expect("socket pcb spec encodes")
    }

    pub fn mcu_spec(style: McuPinPreset, pin_span: (f64, f64)) -> String {
        DecodedSocketSpec {
            owner: SocketHardwareOwner::Mcu,
            pin_style: Some(style),
            quads: Vec::new(),
            quad_spans: Vec::new(),
            contacts: contacts(),
            contact_size_mm: 0.0,
            pin_span: Some(pin_span),
        }
        .encode_spec()
        .expect("socket mcu spec encodes")
    }
}
