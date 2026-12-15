//! Shared runtime fixtures and detached task support for web tests, folded from
//! the former `boardstudio-web-test-runtime` crate. Cross-target: native
//! `VirtualDom` tests and mounted browser tests share these helpers. The
//! detached queue itself lives in `crate::platform`: the wasm backend spawns
//! for real while the native backend queues for `platform::poll_detached`.
pub mod builders;
pub mod firmware_export_test_support;
pub mod in_process_support;
pub mod layout_fixtures;
pub mod project_name_test_support;
#[path = "../source_pcb_test_fixture.rs"]
pub mod source_pcb_test_fixture;

pub use builders::{TestDoc, block_on, default_mech_config, empty_scene, flush_vdom, settle_vdom};

/// Module re-exports preserved from `boardstudio-web-test-runtime`.
pub use crate::{gate_driver, runtime};

pub fn new_native_runtime() -> std::rc::Rc<crate::runtime::Runtime> {
    crate::runtime::Runtime::new()
        .unwrap_or_else(|error| panic!("native runtime fixture initializes: {error}"))
}

#[cfg(test)]
pub(crate) mod socket {
    use boardstudio_model::model::Vec2;

    pub fn contacts() -> Vec<Vec2> {
        vec![Vec2 { x: -7.62, y: 12.7 }, Vec2 { x: -7.62, y: 10.16 }]
    }

    pub fn housing() -> Vec<([Vec2; 2], f64, f64)> {
        vec![(
            [Vec2 { x: -8.89, y: 8.89 }, Vec2 { x: -6.35, y: 13.97 }],
            0.0,
            1.8,
        )]
    }
}
