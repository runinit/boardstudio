//! Bundled VIK module catalogue index and host-connector definition loader.

use boardstudio_model::model::{PartDefinition, PartModel, Vec3};
use boardstudio_web_host::dom;
use serde::Deserialize;
use std::rc::Rc;

thread_local! {
    static BUNDLED_INDEX: std::cell::OnceCell<Rc<ModuleIndex>> = const { std::cell::OnceCell::new() };
    static HOST_CONNECTOR: std::cell::OnceCell<PartDefinition> = const { std::cell::OnceCell::new() };
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleIndex {
    pub format_version: u32,
    pub host_connector_asset: String,
    pub modules: Vec<ModuleIndexEntry>,
}

#[derive(Deserialize)]
pub struct ModuleIndexEntry {
    pub id: String,
    pub row: String,
    pub asset: String,
    pub variant: String,
}

pub fn normalize_host_connector_definition(
    mut definition: PartDefinition,
) -> Result<PartDefinition, String> {
    const MODEL_ASSET: &str =
        "bundled-model:vik/sadekbaroudi-vik/kicad/3dmodels/vik-connector-horizontal.stp";
    definition.id = "vik:source:horizontal-host-connector".into();
    definition.name = "VIK horizontal host connector".into();
    definition.models = Some(vec![PartModel {
        asset_id: MODEL_ASSET.into(),
        offset: Vec3 {
            x: -2.75,
            y: 2.3,
            z: 0.0,
        },
        rotation: Vec3::default(),
        scale: Vec3 {
            x: 1.0,
            y: 1.0,
            z: 1.0,
        },
    }]);
    if let Some(source) = &mut definition.kicad_source {
        source.source = without_embedded_connector_model(&source.source)?;
    }
    Ok(definition)
}

fn without_embedded_connector_model(source: &str) -> Result<String, String> {
    const MARKER: &str = "(model \"../../kicad/3dmodels/vik-connector-horizontal.stp\"";
    let Some(start) = source.find(MARKER) else {
        return Ok(source.to_owned());
    };
    let mut depth = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    for (offset, character) in source[start..].char_indices() {
        if quoted {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                quoted = false;
            }
            continue;
        }
        match character {
            '"' => quoted = true,
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1).ok_or_else(|| {
                    "The source VIK host connector has a malformed embedded model form.".to_string()
                })?;
                if depth == 0 {
                    let end = start + offset + character.len_utf8();
                    return Ok(format!("{}{}", &source[..start], &source[end..]));
                }
            }
            _ => {}
        }
    }
    Err("The source VIK host connector has a malformed embedded model form.".into())
}

pub fn cached_index() -> Option<Rc<ModuleIndex>> {
    BUNDLED_INDEX.with(|cache| cache.get().cloned())
}

pub async fn fetch_json<T: serde::de::DeserializeOwned>(asset: &str) -> Result<T, String> {
    let url = dom::resource_url(asset)?;
    // The inspector and source preview can request the same asset in one
    // render; concurrent duplicate fetches are idempotent reads the browser
    // cache absorbs, so no in-flight dedup is kept.
    let bytes = dom::fetch_bytes(&url)
        .await
        .map_err(|error| format!("Module asset {asset} unavailable: {error}"))?;
    serde_json::from_slice(&bytes)
        .map_err(|error| format!("Module asset {asset} is invalid: {error}"))
}

pub async fn load_index() -> Result<Rc<ModuleIndex>, String> {
    if let Some(index) = cached_index() {
        return Ok(index);
    }
    let index: ModuleIndex = fetch_json("assets/modules-index.json").await?;
    if index.format_version != 1 {
        return Err(format!(
            "Unsupported VIK module catalogue format version: {}",
            index.format_version
        ));
    }
    Ok(BUNDLED_INDEX.with(|cache| cache.get_or_init(|| Rc::new(index)).clone()))
}

pub async fn load_horizontal_host_connector_definition() -> Result<PartDefinition, String> {
    if let Some(definition) = HOST_CONNECTOR.with(|cache| cache.get().cloned()) {
        return Ok(definition);
    }
    let index = load_index().await?;
    let definition =
        normalize_host_connector_definition(fetch_json(&index.host_connector_asset).await?)?;
    Ok(HOST_CONNECTOR.with(|cache| cache.get_or_init(|| definition).clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_connector_normalization_strips_embedded_model_and_sets_bundled_asset() {
        let mut definition: PartDefinition = serde_json::from_value(serde_json::json!({
            "id": "raw-id",
            "name": "Raw Name",
            "kind": "connector",
            "pads": [],
            "courtyard": [],
            "kicadSource": {
                "formatVersion": 1,
                "source": "(footprint \"vik\" (model \"../../kicad/3dmodels/vik-connector-horizontal.stp\" (offset (xyz 0 0 0))))"
            }
        }))
        .unwrap();
        definition = normalize_host_connector_definition(definition).unwrap();
        assert_eq!(definition.id, "vik:source:horizontal-host-connector");
        assert_eq!(definition.name, "VIK horizontal host connector");
        assert_eq!(
            definition.models.as_ref().map(|models| models.len()),
            Some(1)
        );
        assert_eq!(
            definition.models.as_ref().unwrap()[0].asset_id,
            "bundled-model:vik/sadekbaroudi-vik/kicad/3dmodels/vik-connector-horizontal.stp"
        );
        assert_eq!(
            definition.kicad_source.as_ref().unwrap().source,
            "(footprint \"vik\" )"
        );
    }
}
