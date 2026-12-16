#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! Browser worker host services shared by the BoardStudio workers and page.

pub mod offline;
#[cfg(any(feature = "cad", feature = "mechanical"))]
pub mod perf;

// Mechanical workers only write previews. Their tests also read them as the page does.
#[cfg(any(feature = "cad", all(test, feature = "mechanical")))]
mod body_mesh;

#[cfg(feature = "cad")]
pub mod cad_jobs;

#[cfg(feature = "cad")]
pub mod cad_qualification;

#[cfg(all(target_arch = "wasm32", feature = "cad"))]
pub mod cad_worker;

#[cfg(all(feature = "cad", any(test, target_arch = "wasm32")))]
mod cad_diagnostics {
    pub fn error_message(name: Option<&str>, message: Option<&str>, fallback: &str) -> String {
        match (
            name.filter(|s| !s.is_empty()),
            message.filter(|s| !s.is_empty()),
        ) {
            (Some(name), Some(message)) => format!("{name}: {message}"),
            (Some(detail), None) | (None, Some(detail)) => detail.into(),
            (None, None) => fallback.into(),
        }
    }

    #[cfg(test)]
    #[test]
    fn reports_javascript_exception_details_when_available() {
        for (name, message, expected) in [
            (
                Some("RuntimeError"),
                Some("unreachable"),
                "RuntimeError: unreachable",
            ),
            (Some("DataCloneError"), Some(""), "DataCloneError"),
            (None, Some("worker failed"), "worker failed"),
            (None, None, "fallback"),
        ] {
            assert_eq!(error_message(name, message, "fallback"), expected);
        }
    }
}

#[cfg(feature = "mechanical")]
pub mod accepted_mechanical;
