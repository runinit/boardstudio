use boardstudio_contracts::KeycapSpec;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    pub(super) revision: u64,
    pub(super) specs: Vec<KeycapSpec>,
    #[serde(default)]
    pub(super) printable: bool,
}

impl Request {
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(super) fn new(revision: u64, specs: Vec<KeycapSpec>, printable: bool) -> Self {
        Self {
            revision,
            specs,
            printable,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stale_true_export_request_is_rejected_as_unknown_field() {
        let rejected = serde_json::from_value::<Request>(json!({
            "revision": 4,
            "specs": [],
            "export": true
        }))
        .err()
        .expect("stale export payload must fail to deserialize")
        .to_string();
        assert!(
            rejected.contains("unknown field `export`"),
            "stale export callers must fail deserialization, got: {rejected}"
        );
    }

    #[test]
    fn preview_request_omits_export_field() {
        let without_field: Request = serde_json::from_value(json!({
            "revision": 5,
            "specs": []
        }))
        .expect("new preview payload has no export field");
        assert_eq!(without_field.revision, 5);
        assert!(!without_field.printable);
    }
}
