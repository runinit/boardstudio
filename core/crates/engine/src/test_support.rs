//! Builders shared by the engine's unit-test modules.
use super::CommittedScene;
use super::document_format;
use super::mechanical::change::{
    MechanicalChange, MechanicalDimension, MechanicalEdit, MechanicalTarget,
};
use crate::model::{Board, Contour, EditOperation, PartDefinition, ProjectDoc, Vec2};

/// The synthetic outline fixture with the current format version applied in
/// memory, so unit tests keep opening it without owning its version bump.
pub(crate) fn synthetic_outline() -> ProjectDoc {
    let mut document: ProjectDoc = serde_json::from_str(include_str!(
        "../../../tests/fixtures/synthetic-outline.json"
    ))
    .unwrap();
    document.format_version = document_format::CURRENT_VERSION;
    document
}

/// Typed and wire equality of two committed scenes.
pub(crate) fn assert_same(a: &CommittedScene, b: &CommittedScene) {
    assert_eq!(a.scene, b.scene);
    assert_eq!(a.document, b.document);
    assert_eq!(
        serde_json::to_vec(&(&a.scene, &a.document)).unwrap(),
        serde_json::to_vec(&(&b.scene, &b.document)).unwrap(),
    );
}

pub(crate) fn board(id: &str, name: &str) -> Board {
    Board {
        id: id.into(),
        name: name.into(),
        outline_ids: vec![],
        part_ids: vec![],
        net_ids: vec![],
        thickness: 1.6,
        traces: vec![],
        vias: vec![],
    }
}

pub(crate) fn ring(points: &[[f64; 2]], hole: bool) -> Contour {
    Contour {
        points: points.iter().map(|&[x, y]| Vec2 { x, y }).collect(),
        hole,
    }
}

pub(crate) fn wall_thickness_edit(
    board_id: &str,
    value: f64,
    mounting_hole: Option<Box<PartDefinition>>,
) -> EditOperation {
    EditOperation::ApplyMechanicalEdit {
        edit: Box::new(MechanicalEdit {
            target: MechanicalTarget::Board {
                board_id: board_id.into(),
            },
            change: MechanicalChange::SetDimension {
                field: MechanicalDimension::WallThickness,
                value,
            },
            mounting_hole,
        }),
    }
}
