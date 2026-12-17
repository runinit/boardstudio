//! Clearance of vertically swept moving bodies against finalized case material.
pub use crate::case::band_sweep::*;
pub use crate::geometry::BooleanOverlayRule::{self, Difference, Intersect, Union};

mod foam_clearance;
mod travel_cache;
pub(crate) mod validation;

pub use foam_clearance::{clear_foam, clear_foam_bodies};
pub use validation::sections;
#[doc(hidden)]
pub use validation::validate_final;
