#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

#[cfg(all(target_arch = "wasm32", feature = "page"))]
mod shell;

#[cfg(all(test, target_arch = "wasm32", feature = "page"))]
mod page_suite_tests;

fn main() {
    #[cfg(all(target_arch = "wasm32", feature = "page"))]
    {
        boardstudio_web_runtime::perf::record_duration(
            "bs:boot_main_start",
            0.0,
            boardstudio_web_runtime::perf::now(),
        );
        #[cfg(not(debug_assertions))]
        init_release_tracing();
        let _boot_launch = boardstudio_web_runtime::perf::PerfSpan::new("bs:boot_launch");
        dioxus::launch(app);
    }
}

#[cfg(all(target_arch = "wasm32", feature = "page", not(debug_assertions)))]
fn init_release_tracing() {
    use dioxus::logger::tracing::{Level, subscriber};
    use tracing_subscriber::{Registry, filter::filter_fn, layer::SubscriberExt};
    use tracing_wasm::{WASMLayer, WASMLayerConfigBuilder};

    // Keep Dioxus's release console logging and skip the hot signal/memo spans.
    // Dioxus keeps its default logger in diagnostic builds.
    let config = WASMLayerConfigBuilder::new()
        .set_max_level(Level::INFO)
        .build();
    let filter = filter_fn(|metadata| {
        !(metadata.is_span()
            && matches!(
                metadata.target(),
                "dioxus_signals::signal" | "dioxus_signals::memo"
            ))
    });
    let logger = Registry::default()
        .with(WASMLayer::new(config))
        .with(filter);
    let _ = subscriber::set_global_default(logger);
}

#[cfg(all(target_arch = "wasm32", feature = "page"))]
fn app() -> dioxus::prelude::Element {
    dioxus::prelude::use_hook(|| {
        if let Some(root) = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.document_element())
        {
            let _ = root.set_attribute("lang", "en");
        }
    });
    dioxus::prelude::use_context_provider(|| {
        let search = web_sys::window()
            .and_then(|window| window.location().search().ok())
            .unwrap_or_default();
        boardstudio_web_workspaces::library::StressFixturesEnabled(
            boardstudio_web_workspaces::library::stress_fixtures_enabled(&search),
        )
    });
    shell::App()
}
