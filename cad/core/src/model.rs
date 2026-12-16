use crate::layered::brep::{self, Point3};
use crate::mesh::MeshBuffers;
use boardstudio_contracts::Pose3;
use cgmath::InnerSpace;

pub(crate) fn validate_pose(pose: Pose3) -> Result<(), String> {
    pose.validate()
}

/// Opaque exact solids created from a prepared case profile.
pub struct ExactModel {
    pub(crate) regions: Vec<brep::Region>,
    pub(crate) pose: Pose3,
}

impl ExactModel {
    pub(crate) fn empty() -> Self {
        Self {
            regions: Vec::new(),
            pose: Pose3::IDENTITY,
        }
    }

    pub(crate) fn from_region(region: brep::Region) -> Self {
        let mut model = Self::empty();
        model.regions = vec![region];
        model
    }

    pub fn pose(&self) -> Pose3 {
        self.pose
    }

    pub(crate) fn with_pose(mut self, pose: Pose3) -> Self {
        self.pose = pose;
        self
    }

    pub(crate) fn tessellation_pose(&self) -> Result<Option<Pose3>, String> {
        if self.pose.is_identity() {
            return Ok(None);
        }
        validate_pose(self.pose)?;
        Ok(Some(self.pose))
    }

    pub(crate) fn shells(&self) -> impl Iterator<Item = (&brep::Topology, &[brep::Face])> {
        self.regions.iter().flat_map(|region| {
            region
                .shells
                .iter()
                .map(|shell| (&region.topology, shell.as_slice()))
        })
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.shells().next().is_none()
    }

    /// Returns physical-solid and conservative face/edge-occurrence cache costs.
    pub fn cache_complexity(&self) -> (usize, usize) {
        let mut topology = 0usize;
        let mut solids = 0usize;
        for region in &self.regions {
            let mut boundary_uses = 0usize;
            let mut strip_uses = 0usize;
            for face in region.shells.iter().flatten() {
                boundary_uses = boundary_uses.saturating_add(1);
                for ring in &face.rings {
                    boundary_uses = boundary_uses.saturating_add(ring.len());
                }
                strip_uses = strip_uses.saturating_add(face.strips.len().saturating_mul(2));
            }
            solids += region.shells.len();
            topology = topology.saturating_add(
                boundary_uses.max(region.topology.edges.len().saturating_add(strip_uses)),
            );
        }
        (solids, topology)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratedSourceFace {
    pub solid_index: usize,
    pub shell_index: usize,
    pub face_index: usize,
    pub support_kind: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GeneratedAnalysisMesh {
    pub mesh: MeshBuffers,
    pub positions_mm_f64: Vec<f64>,
    pub source_faces: Vec<GeneratedSourceFace>,
    pub triangle_face_occurrence_indices: Vec<usize>,
    pub bounds: [[f64; 3]; 2],
    pub analysis_error_bound_mm: Option<f64>,
    pub mesh_closed_oriented: bool,
    pub deflection_mm: f64,
    pub angular_rad: f64,
}

pub(crate) fn shell_signed_volume(mut triangles: impl Iterator<Item = [Point3; 3]>) -> f64 {
    let Some([reference, _, _]) = triangles.next() else {
        return 0.;
    };
    // The first triangle is incident to the reference, so its contribution is zero.
    triangles
        .map(|[a, b, c]| (a - reference).dot((b - reference).cross(c - reference)) / 6.)
        .sum()
}

pub(crate) fn closed_oriented_shell_triangles(triangles: &[[Point3; 3]]) -> bool {
    closed_oriented_shell_triangle_iter(triangles.iter().copied(), triangles.len())
}

pub(crate) fn closed_oriented_shell_triangle_iter(
    triangles: impl Iterator<Item = [Point3; 3]>,
    triangle_hint: usize,
) -> bool {
    let point = |p: Point3| {
        if !p.x.is_finite() || !p.y.is_finite() || !p.z.is_finite() {
            return None;
        }
        // Exact coordinate identity, with signed zero canonicalized; never weld a gap.
        Some([p.x, p.y, p.z].map(crate::vec3::canonical_f64_bits))
    };
    // FxHash keeps exact generated-shell incidence off the STL critical path on
    // multi-hundred-hole plates. Imported STEP retains randomized hashing.
    crate::mesh::closed_oriented_edges_iter(
        triangles,
        triangle_hint,
        point,
        std::hash::BuildHasherDefault::<crate::fx_hash::FxHasher>::default(),
    )
}
