//! Generators from the infused-kim library.
use crate::registry::License;

const LICENSE: License = License {
    spdx: "CC-BY-NC-SA-4.0",
    author: "@infused-kim",
};

pub mod conn_molex_pico_ezmate_1x02;
pub mod conn_molex_pico_ezmate_1x05;
pub mod icon_bat;
pub mod molex;
pub mod mounting_hole;
pub mod nice_view;
pub mod pads;
pub mod point_debugger;
pub mod smd_0805;
pub mod switch_power;
pub mod switch_reset;
pub mod text;
pub mod trackpoint_mount;
