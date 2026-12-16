/// Imported MX stabilisers: ADR-0010 keeps their world heading in every companion mode. Their
/// position takes the X reflection, and they never raise an uncertain-heading finding.
pub const SYMMETRIC_DEFINITIONS: [&str; 2] = [
    "kicad:marbastlib/STAB_MX_2u",
    "kicad:marbastlib/STAB_MX_6.25u",
];

use crate::model::{
    Layout, Matrix, MirroredExceptionState, MirroredItemKind, Part, Pose2, ProjectDoc,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirroredPair {
    pub id: String,
    pub source: MirrorDestination,
    pub destination: MirrorDestination,
    pub mapping: Pose2,
    pub overrides: Vec<PartOverride>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "camelCase")]
pub enum MirrorDestination {
    SecondBoard(String),
    SameBoardLayout(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartOverride {
    pub source_id: String,
    pub state: MirrorOverride,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "payload", rename_all = "camelCase")]
pub enum MirrorOverride {
    Local(Box<Part>),
    Omitted,
    CompanionPose(Pose2),
}

pub fn mirrored_matrix_id_prefix(pair_id: &str) -> String {
    use std::fmt::Write;
    let mut prefix = String::with_capacity(8 + pair_id.len() * 2);
    prefix.push_str("mirror_");
    for byte in pair_id.bytes() {
        let _ = write!(prefix, "{byte:02x}");
    }
    prefix.push('_');
    prefix
}

pub fn mirrored_matrix_id(pair_id: &str, source_id: &str) -> String {
    let mut id = mirrored_matrix_id_prefix(pair_id);
    id.push_str(source_id);
    id
}

/// The deterministic derived id of one mirrored entity. Matrix ids use the
/// hex-prefixed form; every other kind folds the pair id and kind into the id.
/// This is the single authority for derived identities: the projector, the
/// admission guard and every consumer resolve pairs through it, never through
/// stored correspondence lists.
pub fn mirrored_entity_id(pair: &MirroredPair, kind: &str, source_id: &str) -> String {
    if kind == "matrix" {
        return mirrored_matrix_id(&pair.id, source_id);
    }
    format!("{}/{}/{kind}/{source_id}", pair.id.len(), pair.id)
}

/// The deterministic derived id of one mirrored part. Parts that belong to a
/// mirrored matrix keep their matrix-relative member name under the derived
/// matrix id; every other part folds the pair id into its id.
pub fn mirrored_part_id(doc: &ProjectDoc, pair: &MirroredPair, source_id: &str) -> String {
    for matrix in &doc.matrices {
        if owns_matrix(doc, &pair.source, matrix)
            && matrix.part_ids.iter().any(|id| id == source_id)
            && let Some(member) = source_id.strip_prefix(&format!("matrix/{}/", matrix.id))
        {
            return format!(
                "matrix/{}/{member}",
                mirrored_entity_id(pair, "matrix", &matrix.id)
            );
        }
    }
    mirrored_entity_id(pair, "part", source_id)
}

/// The authored members a mirror location projects: board parts for a second
/// board, layout parts for a same-board layout.
pub fn members<'a>(doc: &'a ProjectDoc, location: &MirrorDestination) -> Option<&'a [String]> {
    match location {
        MirrorDestination::SecondBoard(id) => doc
            .boards
            .iter()
            .find(|board| &board.id == id)
            .map(|board| board.part_ids.as_slice()),
        MirrorDestination::SameBoardLayout(id) => doc
            .layouts
            .iter()
            .find(|layout| &layout.id == id)
            .map(|layout| layout.part_ids.as_slice()),
    }
}

/// Whether `matrix` is authored at `location` and therefore projected.
pub fn owns_matrix(doc: &ProjectDoc, location: &MirrorDestination, matrix: &Matrix) -> bool {
    match location {
        MirrorDestination::SecondBoard(id) => matrix.board_id.as_ref() == Some(id),
        MirrorDestination::SameBoardLayout(id) => doc
            .layouts
            .iter()
            .any(|layout| &layout.id == id && layout.matrix_ids.contains(&matrix.id)),
    }
}

/// Whether `id` is authored at `location`: a direct member or a key of an
/// owned matrix.
pub fn owns_part(doc: &ProjectDoc, location: &MirrorDestination, id: &str) -> bool {
    members(doc, location).is_some_and(|ids| ids.iter().any(|part_id| part_id == id))
        || doc.matrices.iter().any(|matrix| {
            owns_matrix(doc, location, matrix)
                && matrix.part_ids.iter().any(|part_id| part_id == id)
        })
}

/// The sparse override a pair stores for one authored source id, if any.
pub fn override_of<'a>(pair: &'a MirroredPair, source_id: &str) -> Option<&'a MirrorOverride> {
    pair.overrides
        .iter()
        .find(|item| item.source_id == source_id)
        .map(|item| &item.state)
}

/// The `Local` override `Part` for `part_id`, if a pair keeps a local copy under that id.
pub fn local_part<'a>(doc: &'a ProjectDoc, part_id: &str) -> Option<&'a Part> {
    doc.mirrored_pairs
        .iter()
        .flat_map(|pair| &pair.overrides)
        .find_map(|item| match &item.state {
            MirrorOverride::Local(part) if part.id == part_id => Some(part.as_ref()),
            _ => None,
        })
}

/// The authored source deriving `part_id` through one pair, if any, plus the
/// source's sparse override (`None` while fully linked). A `Local` part keeps
/// its stored id, so it resolves through the override's payload rather than
/// the source scan.
pub fn pair_derivation<'a>(
    doc: &'a ProjectDoc,
    pair: &'a MirroredPair,
    part_id: &str,
) -> Option<(&'a str, Option<&'a MirrorOverride>)> {
    for item in &pair.overrides {
        if let MirrorOverride::Local(part) = &item.state
            && part.id == part_id
        {
            return Some((item.source_id.as_str(), Some(&item.state)));
        }
    }
    let mut sources: Vec<&str> = members(doc, &pair.source)
        .map(|ids| ids.iter().map(String::as_str).collect())
        .unwrap_or_default();
    sources.extend(
        doc.matrices
            .iter()
            .filter(|matrix| owns_matrix(doc, &pair.source, matrix))
            .flat_map(|matrix| matrix.part_ids.iter().map(String::as_str)),
    );
    for source_id in sources {
        if mirrored_part_id(doc, pair, source_id) == part_id {
            return Some((source_id, override_of(pair, source_id)));
        }
    }
    None
}

/// The effective state of one derived part id: the pair and authored source
/// that produce it, plus the source's sparse override (`None` while fully
/// linked).
pub fn derived_part<'a>(
    doc: &'a ProjectDoc,
    part_id: &str,
) -> Option<(&'a MirroredPair, &'a str, Option<&'a MirrorOverride>)> {
    doc.mirrored_pairs.iter().find_map(|pair| {
        pair_derivation(doc, pair, part_id).map(|(source, state)| (pair, source, state))
    })
}

/// The pair and authored source deriving `part_id` while linked: a live
/// derived mirror with no `Local` or `Omitted` override (a `CompanionPose`
/// override stays linked). Such a part is not authored.
pub fn linked_source<'a>(
    doc: &'a ProjectDoc,
    part_id: &str,
) -> Option<(&'a MirroredPair, &'a str)> {
    derived_part(doc, part_id).and_then(|(pair, source_id, state)| match state {
        None | Some(MirrorOverride::CompanionPose(_)) => Some((pair, source_id)),
        Some(MirrorOverride::Local(_) | MirrorOverride::Omitted) => None,
    })
}

/// The authored source matrix deriving `matrix_id` through one pair, if any,
/// plus the source's sparse override.
pub fn pair_matrix_derivation<'a>(
    doc: &'a ProjectDoc,
    pair: &'a MirroredPair,
    matrix_id: &str,
) -> Option<(&'a str, Option<&'a MirrorOverride>)> {
    for matrix in &doc.matrices {
        if owns_matrix(doc, &pair.source, matrix)
            && mirrored_matrix_id(&pair.id, &matrix.id) == matrix_id
        {
            return Some((matrix.id.as_str(), override_of(pair, matrix.id.as_str())));
        }
    }
    None
}

/// The authored source matrix deriving `matrix_id`, if any pair derives it.
pub fn derived_matrix<'a>(
    doc: &'a ProjectDoc,
    matrix_id: &str,
) -> Option<(&'a MirroredPair, &'a str, Option<&'a MirrorOverride>)> {
    doc.mirrored_pairs.iter().find_map(|pair| {
        pair_matrix_derivation(doc, pair, matrix_id).map(|(source, state)| (pair, source, state))
    })
}

/// The counterpart matrix ids of `matrix_id`: the derived id when an authored
/// matrix sits at a pair source, or the source id when `matrix_id` is itself
/// a derived mirror. Layout links carry their own records.
pub fn matrix_counterparts(doc: &ProjectDoc, matrix_id: &str) -> Vec<String> {
    let mut counterparts = Vec::new();
    for pair in &doc.mirrored_pairs {
        for matrix in &doc.matrices {
            if !owns_matrix(doc, &pair.source, matrix) {
                continue;
            }
            let derived = mirrored_matrix_id(&pair.id, &matrix.id);
            if matrix.id == matrix_id {
                counterparts.push(derived);
            } else if derived == matrix_id {
                counterparts.push(matrix.id.clone());
            }
        }
    }
    counterparts
}

/// The overlay state covering a derived part or matrix id: the sparse
/// override a pair stores for its source, or `None` while fully linked. A
/// `CompanionPose` override stays linked, so it reports no overlay.
pub fn derived_override_state(
    doc: &ProjectDoc,
    kind: MirroredItemKind,
    id: &str,
) -> Option<MirroredExceptionState> {
    let state = match kind {
        MirroredItemKind::Part => derived_part(doc, id).map(|(_, _, state)| state)?,
        MirroredItemKind::Matrix => derived_matrix(doc, id).map(|(_, _, state)| state)?,
        _ => return None,
    };
    match state {
        None | Some(MirrorOverride::CompanionPose(_)) => None,
        Some(MirrorOverride::Local(_)) => Some(MirroredExceptionState::Local),
        Some(MirrorOverride::Omitted) => Some(MirroredExceptionState::Omitted),
    }
}

/// The layout on `board_id` owning `matrix_id`, if any.
pub fn layout_for_matrix<'a>(
    layouts: &'a [Layout],
    board_id: &str,
    matrix_id: &str,
) -> Option<&'a Layout> {
    layouts.iter().find(|layout| {
        layout.board_id == board_id && layout.matrix_ids.iter().any(|id| id == matrix_id)
    })
}

/// The same-board [`MirroredPair`] containing `layout_id` together with its partner layout.
pub fn same_board_layout_pair<'a>(
    doc: &'a ProjectDoc,
    layout_id: &str,
) -> Option<(&'a MirroredPair, &'a Layout)> {
    doc.mirrored_pairs.iter().find_map(|pair| {
        let (
            MirrorDestination::SameBoardLayout(source_id),
            MirrorDestination::SameBoardLayout(dest_id),
        ) = (&pair.source, &pair.destination)
        else {
            return None;
        };
        let partner_id = if source_id == layout_id {
            dest_id
        } else if dest_id == layout_id {
            source_id
        } else {
            return None;
        };
        let partner = doc.layouts.iter().find(|layout| layout.id == *partner_id)?;
        Some((pair, partner))
    })
}

/// Whether `matrix_id` on `board_id` participates in a same-board [`MirroredPair`],
/// whether as the authored source matrix or as a derived partner matrix.
pub fn matrix_in_same_board_pair(doc: &ProjectDoc, board_id: &str, matrix_id: &str) -> bool {
    if layout_for_matrix(&doc.layouts, board_id, matrix_id)
        .and_then(|layout| same_board_layout_pair(doc, &layout.id))
        .is_some()
    {
        return true;
    }
    let Some((pair, source_id, _)) = derived_matrix(doc, matrix_id) else {
        return false;
    };
    matches!(
        (&pair.source, &pair.destination),
        (
            MirrorDestination::SameBoardLayout(_),
            MirrorDestination::SameBoardLayout(_)
        )
    ) && layout_for_matrix(&doc.layouts, board_id, source_id).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Board, Vec2};

    fn board(id: &str) -> Board {
        Board {
            id: id.into(),
            name: id.into(),
            outline_ids: vec![],
            part_ids: vec![],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        }
    }

    fn matrix(id: &str, board_id: &str) -> Matrix {
        Matrix {
            id: id.into(),
            name: None,
            rows: 1,
            columns: 1,
            pitch: Vec2 { x: 19.0, y: 19.0 },
            origin: Vec2::default(),
            definition_id: "switch".into(),
            part_ids: vec![],
            board_id: Some(board_id.into()),
            mirror: None,
            rotation: None,
            edge_gap: None,
            diode_direction: None,
            column_layout: vec![],
            row_layout: vec![],
            anchor: None,
            cells: vec![],
        }
    }

    fn layout(id: &str, board_id: &str, matrix_ids: Vec<&str>) -> Layout {
        Layout {
            id: id.into(),
            name: id.into(),
            board_id: board_id.into(),
            matrix_ids: matrix_ids.into_iter().map(str::to_owned).collect(),
            part_ids: vec![],
            mirror_link: None,
        }
    }

    fn same_board_doc(resolved_partner_populated: bool) -> (ProjectDoc, String) {
        let mut doc = ProjectDoc::empty("doc", "Doc");
        doc.boards = vec![board("b1"), board("b2")];
        let partner_id = mirrored_matrix_id("pair-1", "m-left");
        doc.matrices = vec![
            matrix("m-left", "b1"),
            matrix("m-free-layout", "b1"),
            matrix("m-free-bare", "b1"),
            matrix("m-cross", "b1"),
            matrix("m-other", "b2"),
        ];
        if resolved_partner_populated {
            doc.matrices.push(matrix(&partner_id, "b1"));
        }
        doc.layouts = vec![
            layout("left", "b1", vec!["m-left"]),
            layout(
                "right",
                "b1",
                if resolved_partner_populated {
                    vec![partner_id.as_str()]
                } else {
                    vec![]
                },
            ),
            layout("free", "b1", vec!["m-free-layout"]),
            layout("cross", "b1", vec!["m-cross"]),
            layout("other", "b2", vec!["m-other"]),
        ];
        doc.mirrored_pairs = vec![
            MirroredPair {
                id: "pair-1".into(),
                source: MirrorDestination::SameBoardLayout("left".into()),
                destination: MirrorDestination::SameBoardLayout("right".into()),
                mapping: Pose2 {
                    at: Vec2 { x: 200.0, y: 0.0 },
                    rotation: 0.0,
                },
                overrides: vec![],
            },
            MirroredPair {
                id: "pair-cross".into(),
                source: MirrorDestination::SecondBoard("b1".into()),
                destination: MirrorDestination::SecondBoard("b2".into()),
                mapping: Pose2 {
                    at: Vec2 { x: 200.0, y: 0.0 },
                    rotation: 0.0,
                },
                overrides: vec![],
            },
        ];
        (doc, partner_id)
    }

    #[test]
    fn same_board_pair_helpers_handle_accepted_and_resolved_states() {
        for resolved in [false, true] {
            let (doc, partner_id) = same_board_doc(resolved);

            assert_eq!(
                layout_for_matrix(&doc.layouts, "b1", "m-left").map(|l| l.id.as_str()),
                Some("left")
            );
            assert_eq!(layout_for_matrix(&doc.layouts, "b1", "m-free-bare"), None);
            assert_eq!(layout_for_matrix(&doc.layouts, "b2", "m-left"), None);

            assert_eq!(
                same_board_layout_pair(&doc, "left")
                    .map(|(p, partner)| (p.id.as_str(), partner.id.as_str())),
                Some(("pair-1", "right"))
            );
            assert_eq!(
                same_board_layout_pair(&doc, "right")
                    .map(|(p, partner)| (p.id.as_str(), partner.id.as_str())),
                Some(("pair-1", "left"))
            );
            assert_eq!(same_board_layout_pair(&doc, "free"), None);

            assert!(matrix_in_same_board_pair(&doc, "b1", "m-left"));
            assert!(matrix_in_same_board_pair(&doc, "b1", &partner_id));
            assert!(!matrix_in_same_board_pair(&doc, "b1", "m-free-layout"));
            assert!(!matrix_in_same_board_pair(&doc, "b1", "m-free-bare"));
            assert!(!matrix_in_same_board_pair(&doc, "b1", "m-cross"));
            assert!(!matrix_in_same_board_pair(
                &doc,
                "b1",
                &mirrored_matrix_id("pair-cross", "m-cross"),
            ));
            assert!(!matrix_in_same_board_pair(&doc, "b2", "m-other"));
            assert!(!matrix_in_same_board_pair(&doc, "b2", "m-left"));
            assert!(!matrix_in_same_board_pair(&doc, "b2", &partner_id));
        }
    }
}
