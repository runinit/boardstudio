//! Layered case and PCB construction. Every operation before topology assembly is planar.
pub(super) mod bands;
pub(crate) mod brep;
mod brep3d;
pub(crate) mod build;
mod chamfer_geom;
mod contours;
mod feature;
mod pcb;
pub(crate) mod preview;
mod region;
pub(crate) mod tessellation;
mod topology;
mod validation;

pub use build::build_layered_case;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod pcb_tests;
