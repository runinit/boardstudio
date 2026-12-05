//! Host-compatible module catalogue projection for the Parts workspace.
//!
//! The production catalogue (wasm) delegates to this module so the same
//! merge/selection projection runs under `cargo test` without a browser.

use boardstudio_application::Scope;
use boardstudio_model::model::ModuleDefinition;
use boardstudio_web_catalogue::module_index::ModuleIndexEntry;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub struct ModuleEntry {
    pub row: String,
    pub definition: Rc<ModuleDefinition>,
    pub(crate) source: EntrySource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntrySource {
    Bundled,
    Project,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModuleVariantChoice {
    pub id: String,
    pub variant: String,
}

#[derive(Default)]
pub struct ModuleCatalogueView {
    pub selected: Option<ModuleEntry>,
    pub variants: Vec<ModuleVariantChoice>,
    pub error: Option<String>,
}

pub(crate) fn catalogue_view(
    id: &str,
    project: &[ModuleDefinition],
    index: &[ModuleIndexEntry],
    bundled: Option<ModuleEntry>,
    error: Option<String>,
) -> ModuleCatalogueView {
    let index_row = |id: &str| {
        index
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| entry.row.as_str())
    };
    let project_row = |definition: &ModuleDefinition| {
        definition
            .catalogue_row
            .as_deref()
            .unwrap_or(&definition.id)
            .to_owned()
    };
    // Read the accepted project synchronously so an accepted edit cannot unmount its editor.
    let selected = project
        .iter()
        .rev()
        .find(|definition| definition.id == id)
        .map(|definition| ModuleEntry {
            row: index_row(id)
                .map(str::to_owned)
                .unwrap_or_else(|| project_row(definition)),
            definition: Rc::new(definition.clone()),
            source: EntrySource::Project,
        })
        .or(bundled);
    let variants = selected
        .as_ref()
        .map(|entry| {
            index
                .iter()
                .filter(|item| item.row == entry.row)
                .map(|item| ModuleVariantChoice {
                    id: item.id.clone(),
                    variant: project
                        .iter()
                        .rev()
                        .find(|definition| definition.id == item.id)
                        .map_or(&item.variant, |definition| &definition.variant)
                        .clone(),
                })
                .chain(
                    project
                        .iter()
                        .filter(|definition| {
                            index_row(&definition.id).is_none()
                                && project_row(definition) == entry.row
                        })
                        .map(|definition| ModuleVariantChoice {
                            id: definition.id.clone(),
                            variant: definition.variant.clone(),
                        }),
                )
                .collect()
        })
        .unwrap_or_default();
    ModuleCatalogueView {
        selected,
        variants,
        error,
    }
}

pub fn selected_id(
    selection: Option<(Option<Scope>, String)>,
    scope: &Option<Scope>,
) -> Option<String> {
    selection.and_then(|(selected_scope, id)| {
        (selected_scope == *scope)
            .then(|| id.strip_prefix("module:").map(str::to_owned))
            .flatten()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn definition(name: &str) -> ModuleDefinition {
        serde_json::from_value(serde_json::json!({
            "id": "module/test", "name": name, "family": "test", "variant": "test",
            "source": {"repository": "test", "revision": "test", "path": "test", "license": "test"},
            "board": {"contours": []}, "electrical": {"protocol": "i2c"}
        }))
        .unwrap()
    }

    #[test]
    fn module_catalogue_refresh_projects_the_accepted_definition_over_cached_source() {
        let bundled = ModuleEntry {
            row: "test".into(),
            definition: Rc::new(definition("bundled")),
            source: EntrySource::Bundled,
        };
        let index = [
            ModuleIndexEntry {
                id: "module/test".into(),
                row: "test".into(),
                asset: "assets/modules/test.json".into(),
                variant: "bundled variant".into(),
            },
            ModuleIndexEntry {
                id: "module/sibling".into(),
                row: "test".into(),
                asset: "assets/modules/sibling.json".into(),
                variant: "sibling variant".into(),
            },
            ModuleIndexEntry {
                id: "module/other".into(),
                row: "other".into(),
                asset: "assets/modules/other.json".into(),
                variant: "other variant".into(),
            },
        ];
        let mut accepted = definition("accepted");
        accepted.variant = "edited variant".into();
        let view = catalogue_view(
            "module/test",
            &[accepted.clone()],
            &index,
            Some(bundled.clone()),
            None,
        );
        let entry = view
            .selected
            .expect("accepted refresh must keep the editor mounted");
        assert_eq!(entry.definition.name, "accepted");
        assert_eq!(entry.source, EntrySource::Project);
        assert_eq!(
            view.variants
                .iter()
                .map(|choice| (choice.id.as_str(), choice.variant.as_str()))
                .collect::<Vec<_>>(),
            [
                ("module/test", "edited variant"),
                ("module/sibling", "sibling variant")
            ]
        );

        let view = catalogue_view("module/test", &[accepted], &[], None, None);
        assert_eq!(view.selected.unwrap().source, EntrySource::Project);
        let view = catalogue_view("module/test", &[], &index, Some(bundled), None);
        assert_eq!(view.selected.unwrap().definition.name, "bundled");
        assert_eq!(view.variants[0].variant, "bundled variant");
        assert!(
            catalogue_view("module/sibling", &[], &index, None, None)
                .selected
                .is_none()
        );
    }

    #[test]
    fn catalogue_selection_follows_only_the_current_scope() {
        let scope = Scope {
            session_epoch: boardstudio_application::SessionEpoch(1),
            scope_epoch: 0,
            document_id: "project".into(),
            board_id: "board".into(),
            instance_id: None,
        };
        assert_eq!(
            selected_id(
                Some((Some(scope.clone()), "module:test".into())),
                &Some(scope.clone())
            ),
            Some("test".into())
        );
        let other = Scope {
            board_id: "other".into(),
            ..scope.clone()
        };
        for owner in [Some(other), None] {
            assert!(
                selected_id(Some((owner, "module:test".into())), &Some(scope.clone())).is_none()
            );
        }
    }
}
