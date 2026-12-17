//! Private, pure mapping from accepted matrix transform fields to existing edit operations.

mod build;
mod catalogue;
mod fields;
mod key_omit;
mod placement;
#[cfg(test)]
mod tests;

pub use build::{build_operation, set_cells_enabled};
pub use catalogue::{
    attachment_component_choices, catalogue_retry_due, component_edit_admitted_by_catalogue,
};
pub use fields::{
    KeyHalfException, MatrixTransformField, MatrixTransformFields, MatrixTransformValue,
    column_angle,
};
pub use key_omit::{
    key_half_exception, key_half_exception_at_resolver, key_half_exception_omitted,
    key_half_exception_resolver,
};
pub use placement::{
    PlacementParameter, PlacementValue, convert_offset_operation, placement_operation,
};
