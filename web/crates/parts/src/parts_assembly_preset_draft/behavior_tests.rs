use super::*;
use boardstudio_model::model::{Side, Vec2};

fn recipe_member(id: &str) -> crate::parts_preview::PartsPreviewRecipeMember {
    let definition: boardstudio_model::model::PartDefinition = serde_json::from_value(
        serde_json::json!({
            "id": "fixture", "name": "Fixture", "kind": "switch",
            "courtyard": [], "pads": []
        }),
    )
    .unwrap();
    crate::parts_preview::PartsPreviewRecipeMember {
        id: id.into(),
        definition,
        assets: Vec::new(),
        at: Vec2 { x: 3.0, y: -4.0 },
        rotation: 90.0,
        side: Side::Front,
        generator_parameters: [("rows".to_string(), serde_json::json!(4))]
            .into_iter()
            .collect(),
    }
}

#[test]
fn from_recipe_maps_members_to_an_editable_defaults_assembly() {
    let assembly = from_recipe("a".into(), "Assembly".into(), vec![recipe_member("m1")]);
    assert_eq!(assembly.id, "a");
    assert_eq!(assembly.name, "Assembly");
    assert_eq!(assembly.members.len(), 1);
    let member = &assembly.members[0];
    assert_eq!(member.id, "m1");
    assert_eq!(member.definition_id.as_deref(), Some("fixture"));
    assert_eq!(member.pose.at.x, 3.0);
    assert_eq!(member.pose.at.y, -4.0);
    assert_eq!(member.pose.rotation, 90.0);
    assert_eq!(member.side, Side::Front);
    assert_eq!(
        member.parameters.as_ref().and_then(|p| p.get("rows")),
        Some(&serde_json::json!(4))
    );
    assert_eq!(member.model_mode, Some(AssemblyModelMode::Defaults));
    assert!(member.models.is_empty());
}
