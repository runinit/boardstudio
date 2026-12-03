use super::exact::{FTriangle, Point};

#[derive(Debug)]
pub(super) struct SurfaceBound {
    pub(super) direct_mm: f64,
    pub(super) precision_mm: f64,
    pub(super) total_mm: f64,
}

pub(super) struct QualifiedSurface {
    pub(super) triangles: Vec<FTriangle>,
    #[cfg(test)]
    pub(super) tags: Vec<usize>,
    pub(super) bound: SurfaceBound,
    pub(super) source_hull: [Point; 2],
    #[cfg(test)]
    pub(super) transform_rounding_mm: f64,
    #[cfg(test)]
    pub(super) repair_displacement_mm: Option<f64>,
}
