use crate::{
    model::GeneratedAnalysisMesh,
    step::{StepFaceOccurrence, StepSourceFace},
};
pub use boardstudio_contracts::qualification::{
    AnalysisMesh, ContactBoxPair, ContactRegion, Containment, ContainmentExclusion, Limits,
    MeshDistance, MeshSettings, SourceLimits, SourceQualification, WorldSourceBound,
};
use serde::Serialize;

/// Numeric evidence plus the single final world view consumed by the provider.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryEvidence {
    pub limits: Limits,
    pub mesh_distance: MeshDistance,
    pub source_bounds: [WorldSourceBound; 2],
    pub contact_region: ContactRegion,
    pub containment: Containment,
    #[serde(skip)]
    pub(crate) world_positions: [Vec<f64>; 2],
    #[serde(skip)]
    pub(crate) counters: [usize; 2],
}

impl QueryEvidence {
    /// Completed exact triangle-pair and visited node-pair counts.
    pub fn query_counters(&self) -> [usize; 2] {
        self.counters
    }

    pub fn world_positions(&self) -> [&[f64]; 2] {
        [&self.world_positions[0], &self.world_positions[1]]
    }
}

pub struct PreparedGeneratedFaceOccurrence {
    pub source_face_index: usize,
    pub solid_occurrence_index: usize,
}

pub struct PreparedGeneratedView<'a> {
    pub emission: &'a GeneratedAnalysisMesh,
    pub face_occurrences: &'a [PreparedGeneratedFaceOccurrence],
}

pub struct PreparedVendorView<'a> {
    pub positions_mm_f64: &'a [[f64; 3]],
    pub triangle_face_occurrence_indices: &'a [usize],
    pub source_faces: &'a [StepSourceFace],
    pub face_occurrences: &'a [StepFaceOccurrence],
}

pub enum PreparedAnalysisView<'a> {
    Generated(PreparedGeneratedView<'a>),
    Vendor(PreparedVendorView<'a>),
}

pub(super) enum Emission {
    Generated {
        mesh: GeneratedAnalysisMesh,
        occurrences: Vec<PreparedGeneratedFaceOccurrence>,
    },
    Vendor {
        positions: Vec<[f64; 3]>,
        tags: Vec<usize>,
        faces: Vec<StepSourceFace>,
        occurrences: Vec<StepFaceOccurrence>,
    },
}

/// Owns immutable final arrays, catalogues, settings and the result of source proof.
/// No caller-authored report can create this object.
pub struct PreparedAnalysisMesh {
    emission: Emission,
    descriptor: AnalysisMesh,
    source: SourceQualification,
}

impl PreparedAnalysisMesh {
    pub(super) fn new(
        emission: Emission,
        descriptor: AnalysisMesh,
        source: SourceQualification,
    ) -> Self {
        Self {
            emission,
            descriptor,
            source,
        }
    }

    pub fn export_view(&self) -> PreparedAnalysisView<'_> {
        match &self.emission {
            Emission::Generated { mesh, occurrences } => {
                PreparedAnalysisView::Generated(PreparedGeneratedView {
                    emission: mesh,
                    face_occurrences: occurrences,
                })
            }
            Emission::Vendor {
                positions,
                tags,
                faces,
                occurrences,
            } => PreparedAnalysisView::Vendor(PreparedVendorView {
                positions_mm_f64: positions,
                triangle_face_occurrence_indices: tags,
                source_faces: faces,
                face_occurrences: occurrences,
            }),
        }
    }

    pub fn analysis_mesh(&self) -> &AnalysisMesh {
        &self.descriptor
    }

    pub fn source_qualification(&self) -> &SourceQualification {
        &self.source
    }

    pub fn retained_storage_bytes(&self) -> Option<usize> {
        fn vector<T>(v: &Vec<T>) -> Option<usize> {
            v.capacity().checked_mul(std::mem::size_of::<T>())
        }
        let mut bytes = std::mem::size_of::<Self>();
        let mut add = |n: usize| -> Option<()> {
            bytes = bytes.checked_add(n)?;
            Some(())
        };
        match &self.emission {
            Emission::Generated { mesh, occurrences } => {
                add(vector(&mesh.mesh.positions)?)?;
                add(vector(&mesh.mesh.normals)?)?;
                add(vector(&mesh.positions_mm_f64)?)?;
                add(vector(&mesh.triangle_face_occurrence_indices)?)?;
                add(vector(&mesh.source_faces)?)?;
                add(vector(occurrences)?)?;
                for face in &mesh.source_faces {
                    add(face.support_kind.capacity())?;
                }
            }
            Emission::Vendor {
                positions,
                tags,
                faces,
                occurrences,
            } => {
                add(vector(positions)?)?;
                add(vector(tags)?)?;
                add(vector(faces)?)?;
                add(vector(occurrences)?)?;
                for face in faces {
                    add(face.support_kind.capacity())?;
                }
            }
        }
        for text in [
            &self.descriptor.version,
            &self.descriptor.mesh_identity,
            &self.descriptor.source_proof,
        ] {
            add(text.capacity())?;
        }
        match &self.source {
            SourceQualification::Unknown { reasons } => {
                add(vector(reasons)?)?;
                for text in reasons {
                    add(text.capacity())?;
                }
            }
            SourceQualification::Bounded {
                class,
                mesh_identity,
                accounting,
                ..
            } => {
                for text in [class, mesh_identity, accounting] {
                    add(text.capacity())?;
                }
            }
        }
        // Exact arithmetic/AST/trace allocations are temporary and dropped before sealing.
        Some(bytes)
    }
}
