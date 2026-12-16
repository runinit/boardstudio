//! The same document relationship drives Parts eligibility and placement.
use boardstudio_model::mirrored_half::MirrorDestination::SecondBoard;
use boardstudio_model::mirrored_half::MirroredPair;
use boardstudio_model::model::ProjectDoc;

pub fn has_unique_mirror_board_pair(document: &ProjectDoc, board_id: &str) -> bool {
    matches!(board_pair_source(document, board_id), Ok(Some((source, _))) if source != board_id)
}

/// Only a projected pair links parts. Mechanical construction alone does not.
pub fn board_pair_source<'a>(
    document: &'a ProjectDoc,
    board_id: &str,
) -> Result<Option<(&'a str, &'a MirroredPair)>, String> {
    let mut pairs = document.mirrored_pairs.iter().filter_map(|pair| {
        let (SecondBoard(source), SecondBoard(dest)) = (&pair.source, &pair.destination) else {
            return None;
        };
        (source == board_id || dest == board_id).then_some((source, dest, pair))
    });
    let Some((source, dest, pair)) = pairs.next() else {
        return Ok(None);
    };
    if pairs.next().is_some() {
        return Err("The selected board has ambiguous mirrored-half ownership.".into());
    }
    if source == dest
        || [source, dest].into_iter().any(|id| {
            document
                .boards
                .iter()
                .filter(|board| &board.id == id)
                .count()
                != 1
        })
    {
        return Err("The selected pair no longer owns two distinct, unique boards.".into());
    }
    Ok(Some((source, pair)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document() -> ProjectDoc {
        let mut document = ProjectDoc::empty("placement-ui", "Placement UI");
        for (id, name) in [("board-main", "Main"), ("board-mirror", "Mirror")] {
            document.boards.push(boardstudio_model::model::Board {
                id: id.into(),
                name: name.into(),
                outline_ids: vec![],
                part_ids: vec![],
                net_ids: vec![],
                thickness: 1.6,
                traces: vec![],
                vias: vec![],
            });
        }
        document
            .mirrored_pairs
            .push(boardstudio_model::mirrored_half::MirroredPair {
                id: "pair".into(),
                source: SecondBoard("board-main".into()),
                destination: SecondBoard("board-mirror".into()),
                mapping: boardstudio_model::model::Pose2 {
                    at: boardstudio_model::model::Vec2 { x: 200.0, y: 0.0 },
                    rotation: 0.0,
                },
                overrides: vec![],
            });
        document
    }

    #[test]
    fn mirror_only_requires_one_distinct_owned_mirror_board() {
        let document = document();
        assert!(has_unique_mirror_board_pair(&document, "board-mirror"));
        assert!(!has_unique_mirror_board_pair(&document, "board-main"));

        let mut ambiguous = document.clone();
        let duplicate_pair = ambiguous.mirrored_pairs[0].clone();
        ambiguous.mirrored_pairs.push(duplicate_pair);
        assert!(!has_unique_mirror_board_pair(&ambiguous, "board-mirror"));

        let mut duplicate_board = document.clone();
        duplicate_board
            .boards
            .push(duplicate_board.boards[1].clone());
        assert!(!has_unique_mirror_board_pair(
            &duplicate_board,
            "board-mirror"
        ));

        let mut unpaired = document.clone();
        unpaired.mirrored_pairs.clear();
        assert!(!has_unique_mirror_board_pair(&unpaired, "board-mirror"));
    }
}
