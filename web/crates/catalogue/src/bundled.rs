//! Entry points into the bundled catalogue for Parts, Layout, PCB and Case.
use crate::catalogue;
use boardstudio_model::model::ProjectDoc;
use std::rc::Rc;

pub async fn load_mounting_hole_definition()
-> Result<Rc<boardstudio_model::model::PartDefinition>, String> {
    let entries = catalogue::load_bundled(false).await?;
    let mut matches = entries.iter().filter(|entry| {
        entry.source == catalogue::CatalogueSource::Generator
            && entry
                .definition
                .generator
                .as_ref()
                .is_some_and(|generator| generator.source == "ceoloide/mounting_hole_npth")
    });
    let definition = matches
        .next()
        .ok_or_else(|| "Bundled mounting-hole template is unavailable.".to_string())?
        .definition
        .clone();
    if matches.next().is_some() {
        return Err("Bundled mounting-hole template is ambiguous.".into());
    }
    Ok(definition)
}

/// Narrow Parts-owned bridge for the Editor's physical-setup intent owner. Package loading and
/// metadata normalization stay private to the catalogue implementation.
pub async fn prepare_physical_setup_proposal(
    accepted: ProjectDoc,
    intent: crate::physical_setup::SetupIntent,
) -> Result<ProjectDoc, String> {
    catalogue::prepare_physical_setup_proposal_from_package(&accepted, intent).await
}

/// Prepare the catalogue resources one physical-setup intent needs.
///
/// The pair-aware proposal is recomputed against the accepted snapshot when Session
/// executes the intent, so this preparation owns the catalogue work: the normalized
/// mounting-hole template Core needs whenever the commit-time proposal establishes a
/// pair. A template that cannot be loaded fails the whole preparation, so no setup
/// is submitted against a pair that cannot be projected.
pub async fn prepare_physical_setup_resources(
    accepted: ProjectDoc,
    intent: crate::physical_setup::SetupIntent,
) -> Result<crate::physical_setup::PreparedSetup, String> {
    let proposal = catalogue::prepare_physical_setup_proposal_with_pair(&accepted, intent)?;
    let mounting_hole = match proposal.mirror_pair {
        Some(_) => Some((*load_mounting_hole_definition().await?).clone()),
        None => None,
    };
    Ok(crate::physical_setup::PreparedSetup { mounting_hole })
}

/// Normalize a matrix-owned clone through the same built-in generator path used by Parts.
pub async fn normalize_matrix_definition(
    definition: boardstudio_model::model::PartDefinition,
) -> Result<boardstudio_model::model::PartDefinition, String> {
    catalogue::normalize_matrix_definition(definition).await
}

pub async fn is_generator_source(source: String) -> Result<bool, String> {
    catalogue::is_generator_source(source).await
}

/// Read the parameter descriptors from the built-in generators. The Parts catalogue remains
/// the sole owner of module loading; PCB receives only the accepted package schema values.
pub async fn generator_parameter_schema(
    source: String,
) -> Result<std::collections::BTreeMap<String, serde_json::Value>, String> {
    catalogue::generator_parameter_schema(&source).await
}

pub async fn load_matrix_templates(
    reversible: bool,
) -> Result<Vec<boardstudio_model::model::PartDefinition>, String> {
    let entries = catalogue::load_bundled(reversible).await?;
    Ok(entries
        .iter()
        .filter(|entry| entry.source == catalogue::CatalogueSource::Generator)
        .map(|entry| (*entry.definition).clone())
        .collect())
}

/// Every bundled catalogue definition, for key-level assembly and attached-component choices.
pub async fn load_all_catalogue_definitions(
    reversible: bool,
) -> Result<Vec<boardstudio_model::model::PartDefinition>, String> {
    let entries = catalogue::load_bundled(reversible).await?;
    Ok(entries
        .iter()
        .map(|entry| (*entry.definition).clone())
        .collect())
}

/// Resolve any selectable item from the construction-normalized bundled catalogue, then apply
/// the accepted project definition with the same precedence as the Parts browser.
pub async fn load_component_definition(
    document: &ProjectDoc,
    definition_id: &str,
) -> Result<boardstudio_model::model::PartDefinition, String> {
    let reversible = reversible_layout(document);
    let bundled = catalogue::load_bundled(reversible).await?;
    let entries = catalogue::merge_project_overrides(&bundled, &document.definitions);
    let definition = entries
        .iter()
        .find(|entry| entry.definition.id == definition_id)
        .ok_or_else(|| "The selected component is no longer in the catalogue.".to_string())?;
    Ok((*definition.definition).clone())
}

pub fn reversible_layout(document: &ProjectDoc) -> bool {
    match document.parameters.get("reversibleLayout") {
        Some(serde_json::Value::Bool(reversible)) => *reversible,
        _ => document
            .hardware
            .as_ref()
            .is_some_and(|hardware| hardware.instances.iter().any(|instance| instance.flipped)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_model::model::HardwareConfiguration;
    use serde_json::json;

    fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
        let mut future = std::pin::pin!(future);
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        match future.as_mut().poll(&mut context) {
            std::task::Poll::Ready(value) => value,
            std::task::Poll::Pending => panic!("the bundled catalogue wrappers do not suspend"),
        }
    }

    fn document_with_instance(flipped: bool) -> ProjectDoc {
        let mut document = ProjectDoc::empty("doc", "Doc");
        let instance = serde_json::from_value(json!({
            "id": "i", "name": "i", "boardId": "b", "half": "left", "role": "r",
            "flipped": flipped, "controllerPartId": null, "mechanical": null
        }))
        .expect("instance fixture");
        document.hardware = Some(HardwareConfiguration {
            instances: vec![instance],
            ..Default::default()
        });
        document
    }

    #[test]
    fn reversible_layout_prefers_the_saved_flag_and_falls_back_to_flipped_instances() {
        assert!(!reversible_layout(&ProjectDoc::empty("doc", "Doc")));
        assert!(reversible_layout(&document_with_instance(true)));
        assert!(!reversible_layout(&document_with_instance(false)));
        for (flag, flipped) in [(true, false), (false, true)] {
            let mut document = document_with_instance(flipped);
            document
                .parameters
                .insert("reversibleLayout".into(), json!(flag));
            assert_eq!(reversible_layout(&document), flag, "the saved flag wins");
        }
    }

    #[test]
    fn component_definitions_resolve_project_overrides_before_bundled_ones() {
        let bundled = block_on(load_all_catalogue_definitions(false)).expect("bundled catalogue");
        let original = bundled
            .first()
            .expect("the bundled catalogue is not empty")
            .clone();

        let untouched = ProjectDoc::empty("doc", "Doc");
        let resolved =
            block_on(load_component_definition(&untouched, &original.id)).expect("bundled id");
        assert_eq!(resolved, original);

        let mut document = ProjectDoc::empty("doc", "Doc");
        let mut override_definition = original.clone();
        override_definition.name = "Project override".into();
        document.definitions.push(override_definition);
        let resolved =
            block_on(load_component_definition(&document, &original.id)).expect("override id");
        assert_eq!(resolved.name, "Project override");

        assert!(block_on(load_component_definition(&untouched, "missing/definition")).is_err());
    }
}
