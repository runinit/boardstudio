//! Daughterboard snapshots, physical attachment frames and editable circuit ownership.
use crate::model::*;
use std::collections::{BTreeMap, BTreeSet};

#[path = "modules/host_connector.rs"]
mod host_connector;

/// Allocate a unique component reference for an embedded circuit member.
pub fn allocate_reference(source: &str, used: &mut BTreeSet<String>) -> String {
    if !source.is_empty() && used.insert(source.to_owned()) {
        return source.to_owned();
    }
    let prefix = source.trim_end_matches(|c: char| c.is_ascii_digit());
    let prefix = if prefix.is_empty() { "U" } else { prefix };
    for index in 1.. {
        let candidate = format!("{prefix}{index}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
    }
    unreachable!("A finite circuit cannot exhaust component references")
}

pub use boardstudio_model::modules::*;

mod circuit;
mod electrical;
mod occupancy;
mod placement;
pub use placement::placed;
mod preview;
pub use circuit::{embed, embedded_findings, remove_circuit};
pub use electrical::{connection_findings, connection_locks, host_requirements};
pub use occupancy::case_findings;
pub use occupancy::{attach_board_supports, attach_case_supports};
pub use placement::finding_markers;
pub use placement::resolve_modules;
pub use placement::resolved_mount_supports;
pub use placement::{remove, set, set_definition};
pub use preview::prepare_preview;

fn active_instances<'a>(
    doc: &'a ProjectDoc,
    board_id: &'a str,
) -> impl Iterator<Item = &'a MountedModule> {
    doc.modules.iter().filter(move |module| {
        module.host_board_id == board_id
            && !module.detached
            && doc.physical_instance_id.as_ref().is_none_or(|id| {
                module
                    .host_instance_id
                    .as_ref()
                    .is_none_or(|host| host == id)
            })
    })
}

fn missing_mount_supports(module: &ResolvedModule) -> Vec<&MechanicalPcbHole> {
    let configured = module
        .mount_supports
        .iter()
        .map(|support| support.mount_id.as_str())
        .collect::<BTreeSet<_>>();
    module
        .mounts
        .iter()
        .filter(|mount| !configured.contains(mount.source_id.as_str()))
        .collect()
}
