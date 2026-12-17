use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BundledModel {
    pub id: &'static str,
    pub filename: &'static str,
    pub media_type: &'static str,
    #[cfg(test)]
    pub source_relative_path: &'static str,
    pub url_path: &'static str,
    pub sha256: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/bundled_ergogen_models.rs"));

pub fn bundled_model(id: &str) -> Option<&'static BundledModel> {
    BUNDLED_MODELS.iter().find(|model| model.id == id)
}

pub fn preview_model_paths() -> impl Iterator<Item = (&'static str, &'static str)> {
    BUNDLED_MODELS
        .iter()
        .map(|model| (model.id, model.url_path))
}

/// The model-file extension Layout/Case preview and footprint export both
/// resolve from an asset filename: STEP, STP, STL or WRL.
pub(crate) fn model_extension(filename: &str) -> Option<&'static str> {
    match filename.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "step" => Some("step"),
        "stp" => Some("stp"),
        "stl" => Some("stl"),
        "wrl" => Some("wrl"),
        _ => None,
    }
}

#[derive(Clone, Copy)]
pub(crate) enum ModelArchive {
    Footprints,
    Handoff,
}

impl ModelArchive {
    pub(crate) async fn load_model_files(
        self,
        document: &boardstudio_model::model::ProjectDoc,
        store: &crate::platform::DocumentStore,
        model_ids: &[String],
        is_current: &impl Fn() -> Result<(), String>,
    ) -> Result<(BTreeMap<String, String>, Vec<(String, Vec<u8>)>), String> {
        let mut model_paths = BTreeMap::new();
        let mut files = Vec::<(String, Vec<u8>)>::new();
        for id in model_ids {
            is_current()?;
            let asset = document.assets.iter().find(|asset| asset.id == *id);
            let (filename, digest) = match asset {
                Some(asset) => (asset.name.as_str(), asset.sha256.as_str()),
                None => {
                    let model = bundled_model(id).ok_or_else(|| {
                        format!("Model asset {id} needs a STEP, STP, STL, or WRL filename")
                    })?;
                    (model.filename, model.sha256)
                }
            };
            let extension = model_extension(filename).ok_or_else(|| {
                format!("Model asset {filename} needs a STEP, STP, STL, or WRL filename")
            })?;
            let bytes = if let Some(asset) = asset {
                let result = store.load_asset(digest.to_ascii_lowercase()).await;
                is_current()?;
                result
                    .map_err(|error| format!("Could not load model asset {}: {error}", asset.name))?
                    .ok_or_else(|| format!("Model asset {} is missing", asset.name))?
                    .to_vec()
            } else {
                let bytes = bundled_model_bytes(id).await;
                is_current()?;
                bytes?
            };
            let actual_digest = boardstudio_core_kernel::hash::sha256_hex(&bytes);
            if !actual_digest.eq_ignore_ascii_case(digest) {
                return Err(format!(
                    "Model asset {filename} failed its content hash check"
                ));
            }
            let path = format!("models/{actual_digest}.{extension}");
            model_paths.insert(id.clone(), path.clone());
            if matches!(self, Self::Handoff) {
                self.push_file(&mut files, path, bytes)?;
            } else if let Some((_, existing)) = files
                .iter()
                .find(|(existing_path, _)| existing_path == &path)
            {
                if existing != &bytes {
                    return Err(format!("Conflicting model files resolve to {path}"));
                }
            } else {
                files.push((path, bytes));
            }
        }
        Ok((model_paths, files))
    }

    pub(crate) fn push_file(
        self,
        files: &mut Vec<(String, Vec<u8>)>,
        path: String,
        bytes: Vec<u8>,
    ) -> Result<(), String> {
        if files.iter().any(|(existing, _)| existing == &path) {
            let archive = match self {
                Self::Footprints => "Footprint export",
                Self::Handoff => "KiCad handoff",
            };
            return Err(format!("{archive} path repeats: {path}"));
        }
        files.push((path, bytes));
        Ok(())
    }
}

pub fn is_generator_source(source: &str) -> Result<bool, String> {
    Ok(boardstudio_core_kernel::generators::is_generator(source))
}

fn standalone_part(
    definition: &boardstudio_model::model::PartDefinition,
) -> boardstudio_model::model::Part {
    use boardstudio_model::model::{Part, Pose2, Side, Vec2};

    Part {
        id: format!("definition:{}", definition.id),
        definition_id: definition.id.clone(),
        reference: "REF**".into(),
        pose: Pose2 {
            at: Vec2::default(),
            rotation: 0.0,
        },
        side: Side::Front,
        anchor: None,
        keycap: None,
        outline: None,
        locked: None,
        properties: None,
        generator_parameters: Some(
            definition
                .generator
                .as_ref()
                .map(|generator| generator.parameters.clone())
                .unwrap_or_default(),
        ),
    }
}

fn supported_generator(definition: &boardstudio_model::model::PartDefinition) -> bool {
    definition.generator.as_ref().is_some_and(|generator| {
        boardstudio_core_kernel::generators::is_generator(&generator.source)
    })
}

/// Model assets rendered by every generator-backed part and assembly member of a document.
pub fn generated_model_ids(
    document: &boardstudio_model::model::ProjectDoc,
) -> Result<Vec<String>, String> {
    use boardstudio_core_kernel::generators::model_asset_ids;
    use boardstudio_model::model::{AssemblyMember, Part, PartDefinition};

    fn assembly_model_part(member: &AssemblyMember, definition: &PartDefinition) -> Part {
        Part {
            keycap: None,
            outline: None,
            id: member.id.clone(),
            definition_id: definition.id.clone(),
            reference: member.id.clone(),
            pose: member.pose,
            side: member.side.clone(),
            anchor: None,
            locked: None,
            properties: None,
            generator_parameters: None,
        }
    }

    let mut ids = Vec::new();
    for definition in &document.definitions {
        if !supported_generator(definition) {
            continue;
        }
        for part in document
            .parts
            .iter()
            .filter(|part| part.definition_id == definition.id)
        {
            ids.extend(model_asset_ids(definition, Some(part))?);
        }
    }

    for assembly in &document.assemblies {
        for member in &assembly.members {
            let Some(definition_id) = member.definition_id.as_deref() else {
                continue;
            };
            let Some(mut definition) = document
                .definitions
                .iter()
                .find(|definition| definition.id == definition_id)
                .cloned()
            else {
                continue;
            };
            if !supported_generator(&definition) {
                continue;
            }
            if let Some(generator) = definition.generator.as_mut()
                && let Some(parameters) = &member.parameters
            {
                generator.parameters.extend(parameters.clone());
            }
            let part = assembly_model_part(member, &definition);
            ids.extend(model_asset_ids(&definition, Some(&part))?);
        }
    }
    Ok(ids)
}

/// Resolves model assets used by every standalone footprint definition. Like the reference
/// `modelFiles`, an unused definition is resolved with a default standalone part, while
/// definitions with instances resolve once per part.
pub fn footprint_export_model_ids(
    document: &boardstudio_model::model::ProjectDoc,
) -> Result<Vec<String>, String> {
    use boardstudio_core_kernel::generators::model_asset_ids;
    use std::collections::HashSet;

    let mut seen = HashSet::new();
    let mut ids = Vec::new();
    let mut push_unique = |values: Vec<String>| {
        for id in values {
            if seen.insert(id.clone()) {
                ids.push(id);
            }
        }
    };

    for definition in &document.definitions {
        push_unique(
            definition
                .models
                .as_deref()
                .unwrap_or_default()
                .iter()
                .map(|model| model.asset_id.clone())
                .collect(),
        );
        if !supported_generator(definition) {
            continue;
        }
        let parts = document
            .parts
            .iter()
            .filter(|part| part.definition_id == definition.id)
            .collect::<Vec<_>>();
        if parts.is_empty() {
            push_unique(model_asset_ids(
                definition,
                Some(&standalone_part(definition)),
            )?);
        } else {
            for part in parts {
                push_unique(model_asset_ids(definition, Some(part))?);
            }
        }
    }
    Ok(ids)
}

/// Resolve the generator-authored model bindings. Assembly authoring calls this when a
/// designer chooses to edit model defaults for a generated component.
pub fn model_bindings(
    definition: &boardstudio_model::model::PartDefinition,
    part: &boardstudio_model::model::Part,
) -> Result<Vec<boardstudio_model::model::PartModel>, String> {
    if !supported_generator(definition) {
        return Ok(definition.models.clone().unwrap_or_default());
    }
    boardstudio_core_kernel::generators::model_bindings(definition, Some(part))
}

pub async fn bundled_model_bytes(id: &str) -> Result<Vec<u8>, String> {
    use boardstudio_web_host::dom;

    let model = bundled_model(id).ok_or_else(|| format!("Bundled model is unavailable: {id}"))?;
    let url = dom::resource_url(model.url_path)?;
    dom::fetch_bytes(&url)
        .await
        .map_err(|error| format!("Could not load bundled model {}: {error}", model.filename))
}

#[cfg(test)]
mod tests {
    use super::{BUNDLED_MODELS, BundledModel, bundled_model};
    use boardstudio_core_kernel::hash::sha256_hex;
    use std::collections::BTreeSet;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn both_archives_use_verified_lowercase_model_paths() {
        use crate::test_support::block_on;
        use boardstudio_model::model::{Asset, ProjectDoc};
        let store = crate::platform::DocumentStore::new();
        let bytes = b"model".to_vec();
        let digest = sha256_hex(&bytes);
        block_on(store.save_asset_bytes(digest.clone(), bytes.clone())).unwrap();
        let mut doc = ProjectDoc::empty("board", "board");
        doc.assets.push(Asset {
            id: "part".into(),
            name: "part.STEP".into(),
            media_type: "model/step".into(),
            sha256: digest.to_ascii_uppercase(),
            license: None,
            source: None,
        });
        for archive in [
            super::ModelArchive::Footprints,
            super::ModelArchive::Handoff,
        ] {
            let (paths, files) =
                block_on(archive.load_model_files(&doc, &store, &["part".into()], &|| Ok(())))
                    .unwrap();
            let path = format!("models/{digest}.step");
            assert_eq!(paths["part"], path);
            assert_eq!(files, [(path, bytes.clone())]);
        }
    }

    #[test]
    fn catalogue_covers_each_react_vendor_model_once_with_safe_static_paths() {
        let models = BUNDLED_MODELS;
        let ids: BTreeSet<_> = models.iter().map(|model| model.id).collect();
        let source_paths: BTreeSet<_> = models
            .iter()
            .map(|model| model.source_relative_path)
            .collect();
        let urls: BTreeSet<_> = models.iter().map(|model| model.url_path).collect();
        assert_eq!(ids.len(), models.len());
        assert_eq!(source_paths.len(), models.len());
        assert_eq!(urls.len(), models.len());
        for model in models {
            assert!(model.id.starts_with("bundled-model:"));
            assert!(model.url_path.starts_with("assets/ergogen-models/model-"));
            assert_eq!(model.sha256.len(), 64);
            assert!(model.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()));
            assert!(!model.url_path.contains(['%', '#', '?', '\\', ':']));
            assert!(
                !model
                    .url_path
                    .split('/')
                    .any(|segment| segment.is_empty() || matches!(segment, "." | ".."))
            );
        }
    }

    #[test]
    fn catalogue_digest_matches_the_exact_staged_vendor_source_file() {
        let vendor_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../ergogen/library/vendor");
        for model in BUNDLED_MODELS {
            let bytes = std::fs::read(vendor_root.join(model.source_relative_path))
                .expect("catalogue source file is available");
            assert_eq!(model.sha256, sha256_hex(&bytes), "{}", model.id);
        }
    }

    #[test]
    fn lookup_preserves_react_thqwgd_source_to_saved_name_aliases() {
        let cases = [
            (
                "bundled-model:thqwgd001/THQWGD001 #1.stp",
                "THQWGD001-rotation.stp",
                "THQWGD001 #1.stp",
            ),
            (
                "bundled-model:thqwgd001/THQWGD001C [2pin] #1.stp",
                "THQWGD001C-2pin.stp",
                "THQWGD001C [2pin] #1.stp",
            ),
            (
                "bundled-model:thqwgd001/THQWGD001C [4pin] #1.stp",
                "THQWGD001C-4pin.stp",
                "THQWGD001C [4pin] #1.stp",
            ),
        ];
        for (id, source_filename, saved_filename) in cases {
            let model: &BundledModel = bundled_model(id).expect("known React model alias");
            assert!(model.source_relative_path.ends_with(source_filename));
            assert_eq!(model.filename, saved_filename);
            assert_eq!(model.media_type, "model/step");
        }
    }

    #[test]
    fn lookup_does_not_turn_unknown_identifiers_into_static_paths() {
        assert!(bundled_model("bundled-model:unknown/secret.step").is_none());
        assert!(bundled_model("https://example.test/model.step").is_none());
        assert!(bundled_model("../model.step").is_none());
    }

    #[test]
    fn lookup_preserves_nested_reference_filenames_from_react_catalogue() {
        let model = bundled_model("bundled-model:infused-kim/trackpoint/TP_Cap_Green_T430.step")
            .expect("nested React model reference");
        assert_eq!(model.filename, "trackpoint/TP_Cap_Green_T430.step");
        assert!(
            model
                .source_relative_path
                .ends_with("trackpoint/TP_Cap_Green_T430.step")
        );
    }
}
