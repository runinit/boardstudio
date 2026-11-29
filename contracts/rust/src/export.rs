use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExportMeshQuality {
    Draft,
    #[default]
    StandardPrint,
    Fine,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExportMeshOptions {
    pub deflection_mm: f64,
    pub angular_rad: f64,
}

impl ExportMeshQuality {
    pub const fn options(self) -> ExportMeshOptions {
        let (deflection_mm, angular_rad) = match self {
            Self::Draft => (0.05, 0.175),
            Self::StandardPrint => (0.01, 0.087),
            Self::Fine => (0.005, 0.044),
        };
        ExportMeshOptions {
            deflection_mm,
            angular_rad,
        }
    }
}

impl Default for ExportMeshOptions {
    fn default() -> Self {
        ExportMeshQuality::default().options()
    }
}

/// Measurements and topology checks on the quantized binary STL geometry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StlVerificationReport {
    pub triangles: u32,
    pub bounds_mm: [[f64; 3]; 2],
    pub volume_cm3: f64,
    pub watertight_f32: bool,
    pub manifold_f32: bool,
    pub deflection_mm: f64,
}
