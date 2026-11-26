//! Pure conversion from a resolved Parts recipe into an editable assembly draft.
use boardstudio_model::model::{AssemblyDefinition, AssemblyMember, AssemblyModelMode, Pose2};

#[cfg(test)]
mod behavior_tests;

pub fn from_recipe(
    id: String,
    name: String,
    members: Vec<crate::parts_preview::PartsPreviewRecipeMember>,
) -> AssemblyDefinition {
    AssemblyDefinition {
        id,
        name,
        members: members
            .into_iter()
            .map(|member| AssemblyMember {
                parameters: Some(member.generator_parameters),
                model_mode: Some(AssemblyModelMode::Defaults),
                id: member.id,
                definition_id: Some(member.definition.id),
                pose: Pose2 {
                    at: member.at,
                    rotation: member.rotation,
                },
                side: member.side,
                models: Vec::new(),
            })
            .collect(),
    }
}
