use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveEntry {
    pub path: String,
    pub buffer_index: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveAssetBuffer {
    pub sha256: String,
    pub buffer_index: u32,
}

/// Maximum compressed project archive accepted by Core and browser file admission.
pub const MAX_PROJECT_ARCHIVE_BYTES: usize = 128 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ArchiveRequest {
    PackProject {
        #[serde(rename = "projectJson")]
        project_json: String,
        #[serde(
            rename = "archiveJson",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        archive_json: Option<String>,
        assets: Vec<ArchiveEntry>,
    },
    UnpackProject,
    PackFiles {
        entries: Vec<ArchiveEntry>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ArchiveReply {
    Packed,
    Unpacked {
        #[serde(rename = "projectJson")]
        project_json: String,
        assets: Vec<ArchiveAssetBuffer>,
    },
    Error {
        message: String,
    },
}
