//! Generators from the ceoloide library.
use crate::registry::License;

const CEOLOIDE_MIT: License = License {
    spdx: "MIT",
    author: "@ceoloide",
};
const INFUSED_KIM_PORT: License = License {
    spdx: "CC-BY-NC-SA-4.0",
    author: "@infused-kim + @ceoloide improvements",
};

pub mod battery_connector_jst_ph_2;
pub mod battery_connector_molex_pico_ezmate_1x02;
pub mod diode_tht_sod123;
pub mod display_nice_view;
pub mod display_shared;
pub mod display_ssd1306;
pub mod led_sk6812mini_e;
pub mod mcu_nice_nano;
pub mod mcu_promicro;
pub mod mcu_supermini_nrf52840;
pub mod mounting_hole_npth;
pub mod mounting_hole_plated;
pub mod power_switch_smd_side;
pub mod reset_switch_smd_side;
pub mod reset_switch_tht_top;
pub mod rotary_encoder_ec11_ec12;
pub mod switch_choc_v1_v2;
pub mod switch_gateron_ks27_ks33;
pub mod switch_mx;
pub mod trrs_pj320a;
pub mod utility_filled_zone;
pub mod utility_keepout_zone;
pub mod utility_logo;
pub mod utility_point_debugger;
pub mod utility_router;
pub mod utility_text;
