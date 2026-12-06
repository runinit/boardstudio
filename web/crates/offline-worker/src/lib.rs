#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! Offline service worker cdylib entry point.

#[cfg(target_arch = "wasm32")]
mod service_worker;
