use boardstudio_core::artifact;
use boardstudio_core::model::{
    ArtifactError, HardwareSource, MechanicalPurposeMapping, ModuleCircuitRepair,
};
use serde_json::{Value, json};
use std::io::{self, BufRead};

fn parse_error_reply(id: &str, message: String) -> String {
    serde_json::to_string(&json!({"kind": "error", "id": id, "error": {"code": "parseError", "message": message, "diagnostics": []}}))
        .unwrap()
}

fn error_reply(id: &str, error: ArtifactError) -> String {
    serde_json::to_string(&json!({"kind": "error", "id": id, "error": error})).unwrap()
}

fn req_str(value: &Value, field: &str) -> Option<String> {
    value.get(field).and_then(Value::as_str).map(str::to_owned)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for line in io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let value: Value = match serde_json::from_str(&line) {
            Ok(value) => value,
            Err(error) => {
                println!(
                    "{}",
                    json!({"kind": "error", "id": "", "error": {"code": "parseError", "message": error.to_string(), "diagnostics": []}})
                );
                continue;
            }
        };
        let id = value
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let kind = value.get("kind").and_then(Value::as_str).unwrap_or("");
        let reply = match kind {
            "import-footprint" => {
                let Some(definition_id) = req_str(&value, "definitionId") else {
                    println!(
                        "{}",
                        parse_error_reply(&id, "missing or invalid definitionId".into())
                    );
                    continue;
                };
                let Some(source) = req_str(&value, "source") else {
                    println!(
                        "{}",
                        parse_error_reply(&id, "missing or invalid source".into())
                    );
                    continue;
                };
                let definition_id = &definition_id;
                let source = &source;
                match artifact::import_footprint(source, definition_id) {
                    Ok(result) => serde_json::to_string(&json!({
                        "kind": "import-footprint",
                        "id": id,
                        "result": result
                    }))
                    .unwrap(),
                    Err(error) => error_reply(&id, error),
                }
            }
            "extract-mechanical" => {
                let Some(source) = req_str(&value, "source") else {
                    println!(
                        "{}",
                        parse_error_reply(&id, "missing or invalid source".into())
                    );
                    continue;
                };
                let source = &source;
                let mappings: Vec<MechanicalPurposeMapping> = match value.get("mappings") {
                    Some(raw) => match serde_json::from_value(raw.clone()) {
                        Ok(mappings) => mappings,
                        Err(error) => {
                            println!("{}", parse_error_reply(&id, error.to_string()));
                            continue;
                        }
                    },
                    None => {
                        println!("{}", parse_error_reply(&id, "missing mappings".into()));
                        continue;
                    }
                };
                let max_deviation_mm = match value.get("maxDeviationMm").and_then(Value::as_f64) {
                    Some(value) => value,
                    None => {
                        println!(
                            "{}",
                            parse_error_reply(&id, "missing or invalid maxDeviationMm".into())
                        );
                        continue;
                    }
                };
                match artifact::extract_mechanical(source, &mappings, max_deviation_mm) {
                    Ok(result) => serde_json::to_string(&json!({
                        "kind": "extract-mechanical",
                        "id": id,
                        "result": result
                    }))
                    .unwrap(),
                    Err(error) => error_reply(&id, error),
                }
            }
            "import-module-board" => {
                let Some(definition_id) = req_str(&value, "definitionId") else {
                    println!(
                        "{}",
                        parse_error_reply(&id, "missing or invalid definitionId".into())
                    );
                    continue;
                };
                let Some(name) = req_str(&value, "name") else {
                    println!(
                        "{}",
                        parse_error_reply(&id, "missing or invalid name".into())
                    );
                    continue;
                };
                let Some(source) = req_str(&value, "source") else {
                    println!(
                        "{}",
                        parse_error_reply(&id, "missing or invalid source".into())
                    );
                    continue;
                };
                let definition_id = &definition_id;
                let name = &name;
                let source = &source;
                let provenance_value = value.get("provenance").cloned();
                let Some(family) = req_str(&value, "family") else {
                    println!(
                        "{}",
                        parse_error_reply(&id, "missing or invalid family".into())
                    );
                    continue;
                };
                let Some(variant) = req_str(&value, "variant") else {
                    println!(
                        "{}",
                        parse_error_reply(&id, "missing or invalid variant".into())
                    );
                    continue;
                };
                let repair: Option<ModuleCircuitRepair> = match value.get("repair") {
                    None | Some(Value::Null) => None,
                    Some(raw) => match serde_json::from_value(raw.clone()) {
                        Ok(repair) => Some(repair),
                        Err(error) => {
                            println!("{}", parse_error_reply(&id, error.to_string()));
                            continue;
                        }
                    },
                };
                match provenance_value
                    .and_then(|raw| serde_json::from_value::<HardwareSource>(raw).ok())
                {
                    None => error_reply(
                        &id,
                        ArtifactError::new(
                            boardstudio_core::model::ArtifactErrorCode::Validation,
                            "missing or invalid provenance".to_owned(),
                        ),
                    ),
                    Some(provenance) => match artifact::import_module_board(
                        source,
                        definition_id,
                        name,
                        provenance,
                        family,
                        variant,
                        repair,
                    ) {
                        Ok(result) => serde_json::to_string(&json!({
                            "kind": "import-module-board",
                            "id": id,
                            "result": result
                        }))
                        .unwrap(),
                        Err(error) => error_reply(&id, error),
                    },
                }
            }
            _ => error_reply(
                &id,
                ArtifactError::new(
                    boardstudio_core::model::ArtifactErrorCode::Validation,
                    format!("Unsupported artifact request kind: {kind}"),
                ),
            ),
        };
        println!("{reply}");
    }
    Ok(())
}
