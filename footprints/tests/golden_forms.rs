//! Geometry, model references and export, checked against the golden fixtures by
//! feeding the recorded render text through the Rust pipeline. No generator is
//! involved, so this verifies the framework independently of any port.
use std::collections::BTreeMap;

use crate::common::{assert_json_eq, generator_fixtures, read_json};
use boardstudio_footprints::models::{model_bindings, preview_model_paths};
use boardstudio_footprints::sexpr::{Expr, parse_forms, serialize};
use serde_json::Value;

struct Recorded {
    generator: String,
    id: String,
    forms: Vec<Expr>,
    case: Value,
}

/// Every case whose render succeeded, with its recorded forms parsed.
fn recorded_cases() -> Vec<Recorded> {
    let mut cases = Vec::new();
    for fixture in generator_fixtures() {
        for case in fixture["cases"].as_array().unwrap() {
            let Some(forms) = case["output"]["forms"]["ok"]["forms"].as_array() else {
                continue;
            };
            let text: Vec<&str> = forms.iter().map(|form| form.as_str().unwrap()).collect();
            let forms = parse_forms(&text.join("\n")).expect("recorded forms parse");
            cases.push(Recorded {
                generator: fixture["source"].as_str().unwrap().to_owned(),
                id: case["id"].as_str().unwrap().to_owned(),
                forms,
                case: case.clone(),
            });
        }
    }
    cases
}

#[test]
fn recorded_forms_round_trip_through_the_parser() {
    for recorded in recorded_cases() {
        let text: Vec<String> = recorded.forms.iter().map(serialize).collect();
        let expected: Vec<&str> = recorded.case["output"]["forms"]["ok"]["forms"]
            .as_array()
            .unwrap()
            .iter()
            .map(|form| form.as_str().unwrap())
            .collect();
        assert_eq!(text, expected, "{} {}", recorded.generator, recorded.id);
    }
}

#[test]
fn preview_paths_follow_the_recorded_rules() {
    let mut compared = 0;
    for recorded in recorded_cases() {
        let Some(ok) = recorded.case["output"]["export"].get("ok") else {
            continue;
        };
        let Ok(bindings) = model_bindings(&recorded.forms) else {
            continue;
        };
        let supplied: BTreeMap<String, String> = bindings
            .iter()
            .filter(|binding| !binding.asset_id.starts_with("unresolved-model:"))
            .map(|binding| {
                (
                    binding.asset_id.clone(),
                    format!("models/{}", binding.asset_id.replace([':', '/'], "_")),
                )
            })
            .collect();
        let paths = preview_model_paths(&bindings, &supplied).unwrap();
        assert_json_eq(
            &serde_json::to_value(&paths).unwrap(),
            &ok["modelPaths"],
            &format!("{} {}", recorded.generator, recorded.id),
        );
        compared += 1;
    }
    assert!(compared > 600);
}

#[test]
fn parser_behaviour_matches_the_provider_fixture() {
    let provider = read_json("provider.json");
    for entry in provider["parseForms"].as_array().unwrap() {
        let source = entry["source"].as_str().unwrap();
        let recorded = &entry["result"];
        match (
            parse_forms(source),
            recorded.get("ok"),
            recorded.get("error"),
        ) {
            (Ok(forms), Some(ok), _) => {
                let text: Vec<Value> = forms
                    .iter()
                    .map(|form| Value::String(serialize(form)))
                    .collect();
                assert_eq!(&Value::Array(text), ok, "{source:?}");
            }
            (Err(error), _, Some(message)) => {
                assert_eq!(error.message(), message.as_str().unwrap(), "{source:?}")
            }
            (result, ..) => panic!("{source:?}: {result:?} vs {recorded}"),
        }
    }
    let ids = &provider["modelAssetIdsForPaths"];
    let paths: Vec<&str> = ids["paths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    let expected: Vec<Option<String>> = ids["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().map(str::to_owned))
        .collect();
    assert_eq!(
        boardstudio_footprints::models::model_asset_ids_for_paths(&paths),
        expected
    );
}
