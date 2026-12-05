# Architecture & Consolidation Plan

**Baseline:** `94d854876`  
**Audit & Review:** CodeGraph index analysis + read-only architectural review by Claude Opus 5.5 High.

## Non-Negotiable Guardrails
- Keep `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` green across `core/crates/*`, `web/crates/runtime`, and `web/crates/worker-host`.
- Zero Cargo manifest warnings, zero circular imports (`codegraph cycles`).
- Never pull non-worker code into `service-worker` (`boardstudio-web-workers --no-default-features --features service-worker`).
- Preserve every `"bs:*"` `performance.measure` span name exactly (`scripts/test-bench-workspaces.py` matches on them).
- Preserve `"preset/<as_str>/<south|north>"` serialized format in `MatrixCell.variant` byte-for-byte.
- Keep `boardstudio_model`'s null-preserving serde layout on `EnvelopeSource` (document hashes/fingerprints depend on it) and keep `GeneratorRef` separate from `PartGenerator` (`parameters` is required in `model`, defaulted in `footprints`).
- Do not touch live sheet-body legacy paths (`build_regions` / `preview_regions` for plates, foam, mid-layers) in these waves.

---

## Wave 1 — Low-Risk Deduplication (3 Disjoint Parallel Lanes)

### Lane A: Web Telemetry & Browser URL Primitives (Codex / GPT-6.2 Sol)
**Owned files:**
- `web/crates/worker-host/src/lib.rs`, `web/crates/worker-host/src/perf.rs`
- `web/crates/worker-host/src/cad_worker/{types,dispatch,client}.rs`
- `web/crates/host/src/lib.rs`, `web/crates/host/src/dom/{web,inert}.rs`
- `web/crates/host/src/renderer_host/web/{scene,module}.rs`
- `web/crates/runtime/src/perf.rs`, `web/crates/runtime/src/platform/{web,memory}.rs`

**Changes:**
1. Make `worker-host::perf` the single shared `PerfSpan` / `now()` / `record_duration()` module, gated `#[cfg(any(feature = "cad", feature = "mechanical"))]` (never compiled into `service-worker`).
2. Re-export `perf` from `host` under `#[cfg(feature = "page")]`, turn `runtime::perf` into a `pub use` re-export, remove duplicate `inline_js` perf blocks from `host/src/renderer_host/web/scene.rs` and `worker-host/src/cad_worker/types.rs` (have `cad_worker` call `crate::perf::now()`).
3. Make `host::dom::{resource_url, deployment_prefix}` canonical (both `web.rs` and `inert.rs`), delete the duplicate `resource_url` in `host/src/renderer_host/web/module.rs`, and have `runtime/src/platform/{web,memory}.rs` delegate to `host::dom`.

### Lane B: Matrix Preset, SwitchOrientation & ExistingHalfOwner (Antigravity / Gemini 4 Hydrogen)
**Owned files:**
- `web/crates/catalogue/src/matrix_setup_operation.rs` (+ its test module)
- `web/crates/ui-model/Cargo.toml`, `web/crates/ui-model/src/handoffs.rs`
- `web/crates/layout-core/src/matrix_preset_logic.rs`
- `web/crates/parts/src/parts.rs`, `web/crates/parts/src/parts/assembly_editor.rs`, `web/crates/parts/src/parts/assembly_editor/recipes.rs`
- `web/crates/layout/src/objects.rs`, `web/crates/layout/src/objects/{matrix_setup,matrix_setup_fields,matrix_preset,matrix_inspector,existing_half}.rs`, `web/crates/layout/src/objects/mirrored_pair/form.rs`, `web/crates/layout/src/workspace/runtime_providers.rs`
- `Cargo.lock` (updated for the single new `ui-model → catalogue` path dependency)

**Changes:**
1. Consolidate the 3 identical 8-variant matrix preset enums (`MatrixSetupPreset`, `MatrixPresetId`, `MatrixPreset`) onto `boardstudio_web_catalogue::matrix_setup_operation::MatrixSetupPreset` (moving `ALL`, `label`, `parse`, and `from_flags(choc, hotswap, rgb)` there; preserving `as_str()` byte-identically).
2. Re-export `MatrixSetupPreset as MatrixPresetId` and the unified `SwitchOrientation` (with `Default::South` + `as_str()`) from `ui-model::handoffs` (or canonical in `catalogue` / `ui-model` with zero duplicate enums and zero manual match-converters in `parts.rs:75`, `matrix_preset_logic.rs:61`, `matrix_setup.rs:336`, `matrix_setup_fields.rs:29`, `recipes.rs:97`).
3. Embed `ScopedOwner` in `ExistingHalfOwner` (`layout/src/objects/existing_half.rs`) instead of manually mirroring its fields.

### Lane C: Unified Keycap Size Helper (Muse / Muse Spark 1.3 max)
**Owned files:**
- `core/crates/model/src/keycaps.rs`
- `core/crates/engine/src/keycaps.rs`
- `web/crates/workspaces/src/keycap_support.rs` (+ tests)
- `web/crates/ui-shared/src/viewport_3d/geometry.rs`

**Changes:**
1. Add `boardstudio_model::keycaps::keycap_display_size(part, def, units)` implementing the canonical `units * 19.05 - 0.85` formula with fallback `part → definition → 18.2 mm`.
2. Replace the 3 copies in `core/crates/engine/src/keycaps.rs:224`, `web/crates/workspaces/src/keycap_support.rs:28`, and `web/crates/ui-shared/src/viewport_3d/geometry.rs:400` (fixing the 0.2 mm 3D viewport default drift from `18.0` → `18.2` mm).

---

## Wave 2 — Crate Boundaries & Core/Contracts Type Cutover (3 Disjoint Parallel Lanes)

### Lane E: Move `captured_case` from `web/crates/host` → `web/crates/runtime`
**Owned files:**
- `web/crates/host/{Cargo.toml, src/lib.rs, src/captured_case*}`
- `web/crates/runtime/src/{lib.rs, captured_case*, runtime.rs, runtime/*.rs}`
- Caller updates in `web/crates/case/`, `web/crates/ui-shared/src/viewport_3d/host/scene.rs`, `web/crates/ui-model/src/mechanical_export.rs`, `web/src/page_suite_tests/mechanical_source_export_browser_tests.rs`

**Changes:**
- Move `captured_case` out of `host` into `runtime` so `boardstudio-core-mechanical` is removed from `web/crates/host/Cargo.toml` and `captured_case`'s ~1,000 unit tests always execute under `cargo test -p boardstudio-web-runtime`.

### Lane F: Cut Sideways `web/crates/pcb → web/crates/parts` Dependency
**Owned files:**
- `web/crates/catalogue/src/{lib.rs, module_index.rs}`
- `web/crates/parts/src/parts/modules_catalogue_logic.rs`
- `web/crates/pcb/{Cargo.toml, src/pcb_module_inspector.rs}`

**Changes:**
- Move `ModuleIndex`, `ModuleIndexEntry`, `BUNDLED_INDEX`, `HOST_CONNECTOR`, `fetch_json` (calling `boardstudio_web_host::dom::resource_url`), `load_index`, `normalize_host_connector_definition`, and `load_horizontal_host_connector_definition` into `catalogue::module_index`.
- Remove `boardstudio-web-parts` from `web/crates/pcb/Cargo.toml`.

### Lane G: Leaf Part/Pad/Net Types into `boardstudio-contracts`
**Owned files:**
- `contracts/rust/src/{lib.rs, part_types.rs}`
- `footprints/src/types.rs`
- `core/crates/model/src/model/{components/parts.rs, protocol.rs}`
- `core/crates/kernel/src/generators.rs` (+ `core/crates/artifact/src/artifact/kicad/generation.rs` if `ReservedNet` conversion simplifies cleanly)

**Changes:**
- Move shared leaf types (`PadShape`, `Pad`, `ModelBinding`, `PartKind`, `EnvelopeOrigin`, `EnvelopeSource`, `MatrixTerminals`, `ReservedNet`) into `boardstudio-contracts` preserving `model`'s exact serde format (including null-preserving `EnvelopeSource`) and `footprints`'s extra derives (`Copy`, `Eq`).
- Re-export them from `footprints/src/types.rs` and `core/crates/model`, and delete the `serde_json` `convert` round-trips for pads/courtyard in `kernel/src/generators.rs`.
- Verify `cd cad && cargo check --locked` alongside root workspace tests.

---

## Wave Status Tracker
- [x] **Wave 1** — Lanes A (`49afaaf90`), B (`a1a4f7c5f`), C (`c004e6883`) + polish (`71a87bbf6`) + `check.py repo tooling` + `build-web.py` WASM check + Sonnet 5.5 High review (zero Blocker/High; Medium `deployment_prefix` cleanup applied)
- [x] **Wave 2** — Lanes F (`cf97e1015`), E (`a2a55a4be`), G (`5e76d9093`) + Opus 5.5 High review fixes (H1 `clone_on_copy`, L1–L3) + full `scripts/check.py`
