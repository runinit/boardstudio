//! Complete vendor STEP assets with retained source and derived preview data.
mod assembly;
mod cadmpeg;
mod cuboid;
mod records;
mod scene;
mod types;
mod units;
mod wireframe;
pub use types::{
    ImportedStep, StepAccuracy, StepFaceOccurrence, StepImportOptions, StepSourceFace,
};
pub use units::precision::{StepPrecision, StepUncertainty};
pub use wireframe::{StepLineOccurrence, StepLinePresentation};

use crate::mesh::MeshBuffers;
use step_p21::parser;
use types::TOLERANCE_MM;

const MAX_STEP_BYTES: usize = 32 * 1024 * 1024;

pub fn mesh_imported_step(model: &ImportedStep) -> Result<MeshBuffers, String> {
    if !model.wireframe.is_empty() {
        return Err("STEP source curves require line-capable presentation".into());
    }
    Ok(MeshBuffers {
        positions: model.mesh.positions.clone(),
        normals: model.mesh.normals.clone(),
    })
}

pub fn import_step(bytes: Vec<u8>) -> Result<ImportedStep, String> {
    import_step_with_options(bytes, StepImportOptions::default())
}

pub fn import_step_with_options(
    bytes: Vec<u8>,
    options: StepImportOptions,
) -> Result<ImportedStep, String> {
    import(bytes, options).map_err(|error| format!("STEP import failed: {error}"))
}

fn import(bytes: Vec<u8>, options: StepImportOptions) -> Result<ImportedStep, String> {
    if bytes.is_empty() || bytes.len() > MAX_STEP_BYTES {
        return Err("invalid file size".into());
    }
    if let Some(budget) = options.preview_repair_budget_mm
        && (!budget.is_finite() || budget <= 0.0)
    {
        return Err("previewRepairBudgetMm must be finite and positive".into());
    }
    let deflection_mm = match options.target_deflection_mm {
        Some(target) => {
            if !target.is_finite() || target <= 0.0 {
                return Err("targetDeflectionMm must be finite and positive".into());
            }
            target.min(TOLERANCE_MM)
        }
        None => TOLERANCE_MM,
    };
    let exchange = parser::parse(&units::decode_step_bytes(&bytes))
        .map_err(|error| format!("source AST: {error}"))?;
    if exchange.data.len() != 1 {
        return Err("STEP input requires exactly one DATA section".into());
    }
    let precision = units::precision::resolve(&exchange)?;
    let representation_units = units::length_factors(&exchange)?;
    let shape_items = units::representation_items(&exchange)?;
    cadmpeg::build(
        bytes,
        exchange,
        shape_items,
        representation_units,
        precision,
        options,
        deflection_mm,
    )
}

#[cfg(test)]
mod numerical_underflow_tests {
    use super::types::{fallback_triangle_has_representable_area, push_render_degraded_triangle};
    use crate::layered::brep::Point3;

    #[test]
    fn tiny_cross_product_retains_real_fallback_append() {
        let mut buffers = crate::mesh::MeshBuffers::default();
        let a = Point3::new(0.0, 0.0, 0.0);
        let b = Point3::new(1e-100, 0.0, 0.0);
        let c = Point3::new(0.0, 1e-100, 0.0);
        // Real production append path: must succeed despite the squared magnitude
        // underflowing to zero, and must emit a finite unit normal along +Z.
        push_render_degraded_triangle(&mut buffers, [a, b, c])
            .expect("representably nonzero fallback triangle must not be refused");
        assert_eq!(buffers.positions.len(), 9);
        assert_eq!(buffers.normals.len(), 9);
        for value in buffers.positions.iter().chain(&buffers.normals) {
            assert!(value.is_finite(), "all emitted coordinates must be finite");
        }
        // Positions are the f32 casts of the (subnormal) inputs.
        for (index, coordinate) in [a.x, a.y, a.z, b.x, b.y, b.z, c.x, c.y, c.z]
            .iter()
            .enumerate()
        {
            assert_eq!(buffers.positions[index], *coordinate as f32);
        }
        // Unit normal points along +Z.
        for vertex in 0..3 {
            assert!((buffers.normals[vertex * 3] - 0.0).abs() < 1e-6);
            assert!((buffers.normals[vertex * 3 + 1] - 0.0).abs() < 1e-6);
            assert!((buffers.normals[vertex * 3 + 2] - 1.0).abs() < 1e-6);
        }
        // The predicate remains a useful filter guard.
        assert!(fallback_triangle_has_representable_area([a, b, c]));
    }

    #[test]
    fn genuinely_degenerate_triangle_is_refused() {
        let mut buffers = crate::mesh::MeshBuffers::default();
        let a = Point3::new(0.0, 0.0, 0.0);
        let b = Point3::new(1.0, 0.0, 0.0);
        let c = Point3::new(2.0, 0.0, 0.0);
        assert!(!fallback_triangle_has_representable_area([a, b, c]));
        assert!(push_render_degraded_triangle(&mut buffers, [a, b, c]).is_err());
    }
}

#[cfg(test)]
mod invariant_tests;

#[cfg(test)]
mod surface_preview_tests;
