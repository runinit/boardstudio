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
