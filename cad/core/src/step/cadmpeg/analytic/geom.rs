use crate::layered::brep::Point3;
use cadmpeg_ir::eval::{admission::EvaluationAdmission, model_curve_point_by_id};
use cadmpeg_ir::ids::{CurveId, VertexId};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};

pub(in crate::step::cadmpeg) struct Geometry<'ir> {
    pub(super) index: ModelIndex<'ir>,
}

pub(super) fn point3(p: cadmpeg_ir::math::Point3) -> Point3 {
    Point3::new(p.x, p.y, p.z)
}

impl<'ir> Geometry<'ir> {
    pub(in crate::step::cadmpeg) fn new(ir: &'ir cadmpeg_ir::CadIr) -> Self {
        Self {
            index: ModelIndex::new_model_only(ir),
        }
    }

    pub(super) fn vertex(&self, vertex: &VertexId) -> Option<Point3> {
        let vertex = self.index.vertices(vertex.as_str(), StandardIndex)?;
        let point = self.index.points(vertex.point.as_str(), StandardIndex)?;
        Some(point3(point.position().get()))
    }

    pub(super) fn point(&self, curve: &CurveId, t: f64) -> Option<Point3> {
        model_curve_point_by_id(EvaluationAdmission::Standard, &self.index, curve, t)
            .ok()
            .map(|p| point3(p.get()))
    }
}
