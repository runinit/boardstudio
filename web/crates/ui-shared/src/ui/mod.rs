//! Re-exports of leaf UI components from `boardstudio-web-ui-primitives` plus
//! the panel-aware `sidenav` component.
pub use boardstudio_web_ui_primitives::ui::*;
pub mod sidenav;

#[cfg(test)]
mod sidenav_copy_rules_tests {
    const FORBIDDEN: &[&str] = &[
        "script {",
        "dangerous_inner_html",
        "document::eval",
        "eval(",
        "addEventListener",
        "use icons::",
        "dark:border-",
        " border ",
        "border-transparent",
        "border-border",
    ];

    #[test]
    fn sidenav_copy_records_provenance_data_slots_and_avoids_forbidden_patterns() {
        let source = include_str!("sidenav.rs");
        assert!(source.contains("7120636e68556ddd023a4ec8e083663c7b745318"));
        assert!(source.contains("rust-ui-MIT.txt"));
        assert!(source.contains("\"data-slot\""));
        let code: String = source
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        for needle in FORBIDDEN {
            assert!(!code.contains(needle), "sidenav: contains `{needle}`");
        }
    }
}
