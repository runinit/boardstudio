//! Defaults for supported mechanical presets.
use boardstudio_core_mechanical_compilers::mechanical::{MechanicalTarget, effective_inputs};
use boardstudio_model::model::{MechanicalConfiguration, ProjectDoc};

/// The board's mechanical configuration: its stored canonical settings, or Core's
/// reference defaults when the board has none.
///
/// Core owns the defaults, the switch-family inference and the standard layer
/// processes; this adapter reads them through the approved effective-input path, so
/// there is exactly one implementation of each default. A stored configuration is
/// returned exactly as accepted, as before.
pub fn initial_settings(
    document: &ProjectDoc,
    board_id: &str,
) -> Result<MechanicalConfiguration, String> {
    if let Some(config) = document
        .mechanical
        .as_ref()
        .filter(|c| c.board_id == board_id)
    {
        return Ok(config.clone());
    }
    // The accepted contour projection is not an input to a defaulted board
    // configuration, so this read passes none.
    effective_inputs(
        document,
        &[],
        &MechanicalTarget::Board {
            board_id: board_id.to_owned(),
        },
    )
    .map(|inputs| inputs.configuration)
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_model::model::Board;

    fn board(id: &str, thickness: f64) -> Board {
        Board {
            id: id.into(),
            name: id.into(),
            outline_ids: vec![],
            part_ids: vec![],
            net_ids: vec![],
            thickness,
            traces: vec![],
            vias: vec![],
        }
    }

    fn document(board: Board) -> ProjectDoc {
        let mut document = ProjectDoc::empty("project", "Fixture");
        document.boards.push(board);
        document
    }

    #[test]
    fn a_fresh_board_resolves_core_defaults_with_its_pcb_thickness_and_layer_processes() {
        let settings = initial_settings(&document(board("board", 2.4)), "board")
            .expect("a fresh board resolves its defaults");
        assert_eq!(settings.board_id, "board");
        assert_eq!(settings.pcb_thickness, 2.4);
        let processes = settings
            .part_processes
            .expect("the layer processes are set");
        assert_eq!(
            processes
                .iter()
                .map(|process| process.part_id.as_str())
                .collect::<Vec<_>>(),
            vec!["plate", "plate-foam", "bottom-foam", "bottom"]
        );
        let missing = initial_settings(&document(board("board", 0.0)), "board").unwrap();
        assert!(
            missing.pcb_thickness > 0.0,
            "a missing thickness falls back"
        );
    }

    #[test]
    fn a_stored_configuration_is_returned_exactly_as_accepted() {
        let mut doc = document(board("board", 1.6));
        let mut stored = initial_settings(&doc, "board").unwrap();
        stored.wall_thickness = 2.9;
        stored.plate_thickness = 1.9;
        stored.mounts = vec![boardstudio_model::model::Mount {
            id: "mount-1".into(),
            at: boardstudio_model::model::Vec2 { x: 1.0, y: 2.0 },
            kind: boardstudio_model::model::MountKind::Hole,
            hole_diameter: 2.2,
            boss_diameter: None,
            height: None,
        }];
        doc.mechanical = Some(stored.clone());
        assert_eq!(initial_settings(&doc, "board").unwrap(), stored);
    }

    #[test]
    fn an_unknown_board_has_no_defaults() {
        assert!(initial_settings(&document(board("board", 1.6)), "missing").is_err());
    }
}
