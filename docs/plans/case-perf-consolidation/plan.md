# Case & Performance Codebase Consolidation Plan

Baseline: `dev` @ `924a120da` (`53314494d..924a120da` added `+62.8k` prod / `+26.8k` test Rust LOC).
Reviewed by Claude Opus 5.5 (High) before execution.

## Guardrails (All Waves)

1. **Strictly disjoint file ownership per concurrent lane.** Never touch files outside your lane's owned paths.
2. **Preserve all `AGENTS.md` and `CODING_STANDARDS.md` invariants:**
   - `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` in `core/crates/*` and `web/crates/runtime`.
   - Keep `CaseSceneFidelity::Draft` (cold Case / failed / blocked 3D feedback) and live handle-drag proxies (`oriented_box_proxy`, `boss_cylinder_proxy`).
   - Keep `MechanicalConstructionOwnership::Legacy` (serde `#[default]`) and `tray_shared` untouched.
   - Keep `KiCad` FNV-1a fingerprints bit-identical.
   - Do not pull `lyon` or `spade` into page WASM.
   - Never delete invariant/"why" comments to pad LOC.
3. **Shared build lock & fast worktree verification:** Bind `exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9 && export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"` and run only fast crate-scoped tests/checks inside worktrees. Full `scripts/check.py` runs on the coordinator branch after merging each wave.
4. **Mandatory read-only review** on the merged branch before closing each wave.

---

## Wave 1 — Correctness Fix & Pure Deletions (3 Parallel Lanes) — DONE

- [x] **Lane W1-A (`core/crates/mechanical/**`, `core/crates/model/**`)**
  - **Bug fix (test-first):** Add a failing test for the lid-boss base placement bug in `core/crates/mechanical/src/mechanical/joints.rs` (`CaseKind::Lid` must hang bosses from the roof `wall_z_max - height`, matching `two_piece.rs` and `sculpting.rs`, not `base + thickness`).
  - **Consolidation:** Unify the 3 copies of mount boss/drill `BodyOp` lowering (`compilers/two_piece.rs`, `compilers/sculpting.rs`, `joints.rs`) into `compilers/exact_lowering.rs`, preserving unique op IDs (`boss:{id}`, then `:2`...) when multiple bosses share a mount/joint ID.
  - **Deletion:** Remove dead `GasketTabProfile` enum and its serde test from `core/crates/model/src/model/enclosure.rs` (keep `FlexSlotSpec`).
  - **Gate:** `cargo nextest run -p boardstudio-model -p boardstudio-core-mechanical`.

- [x] **Lane W1-B (`cad/wasm/**`, `cad/scripts/**`, `cad/README.md`, `renderer/**`)**
  - **CAD cache simplification:** Delete 626-LOC `GeometryHasher` and `geometry_hash` from `cad/wasm/src/model/generated/cache.rs`; scan the <=64-entry cache by `scope ==` and `same_geometry` (with optional lightweight scalar prefilter if helpful). Replace 127-LOC `estimated_ir_bytes` with a ~15-line rough top-level capacity estimate. Simplify `stl_model`/`step_model` wrappers.
  - **CAD WASM dead exports:** Delete unused `JsValue` exports (`build_case`, `preview_body`, `build_assembly`, `export_cached_assembly`) in `cad/wasm/src/model/generated.rs`, update `cad/scripts/browser-smoke/smoke.html` and `cad/README.md` to use the `_json` twins, and remove Rust tests that only cover the removed exports (`build_assembly_data` in `generated/tests.rs`).
  - **Renderer dead scene kinds:** Delete unused `"case"` and `"bodyPatch"` branches in `renderer/src/wasm/scene.rs` (keep `bodies` for `"assembly"`), delete `case_mesh`, `component_previews`, `ComponentInput`, `ModelTransformInput` in `renderer/src/wasm.rs`, delete `component_model_transform` in `renderer/src/math.rs` and its test in `renderer/src/lib.rs`, and gate test-only `surface_mesh` in `renderer/src/geometry.rs` under `#[cfg(test)]`.
  - **Gate:** `cargo nextest run -p boardstudio-renderer`, `cargo check --manifest-path cad/Cargo.toml --workspace --tests`, and `cargo test --manifest-path cad/Cargo.toml -p boardstudio-cad-wasm`.

- [x] **Lane W1-C (`web/crates/worker-host/**`, `web/crates/runtime/**`, `web/crates/ui-shared/**`)**
  - **Worker-host dead fallback:** Delete unused untagged `MechanicalRequest` fallback in `web/crates/worker-host/src/accepted_mechanical.rs` and the legacy half of its round-trip test.
  - **Runtime + ui-shared dead variant:** Delete never-constructed `CaseSceneFidelity::FastPreview` (`web/crates/runtime/src/case_generation_lifecycle.rs`) and its references/test in `web/crates/ui-shared/src/viewport_3d/host/scene.rs`.
  - **Runtime worker RPC dedup:** Extract shared `call_worker_json<Req, Resp>` in `web/crates/runtime/src/runtime/sources/accepted_mechanical.rs` (~55–65 LOC saved), keeping per-caller preview deduplication intact.
  - **Gate:** `cargo nextest run -p boardstudio-web-worker-host -p boardstudio-web-runtime -p boardstudio-web-ui-shared`.

- [x] **Wave 1 Merge, Full `check.py`, and Read-Only Review** (0 Blocker / 0 High / 1 Medium ported to `full_assembly_data`)

---

## Wave 2 — Within-Crate Deduplication & Boundary Cleanup (3 Parallel Lanes) — DONE

- [x] **Lane W2-A (`core/crates/mechanical/**`, `core/crates/kernel/**`, `core/crates/model/**`)**
  - Widen `kernel::geometry2d::point_ring_distance` (and reuse `bounds_min_distance`, `points_bounds`, `point_segment_distance`) in `dfm.rs`, `live_interference/geometry.rs`, `gasket/internal/motion.rs`, and `compilers/attachments.rs`.
  - Replace hardcoded `ports::legacy_spec` with `boardstudio_footprints::registry::port_interfaces` fallback (pinning any per-source differences like `reset_switch_smd_side` in a test first).
  - Collapse boilerplate: `resolve_magnet_closures` vs `resolve_closures` (`gasket/internal/planning.rs`), `AttachmentSide` frame matrices + corridor anchor dedup (`compilers/attachments.rs` + `ports.rs`), `emit_tray_stack_joints` (`compilers.rs`), `profile_extrusions` vs `stock_extrusions` (`two_piece.rs`/`sculpting.rs`), `ModularAttachments::validate` (`enclosure.rs`).
  - Wave 1 Low follow-ups: move `blind_seat_points`/`near_blind_seat` into `exact_lowering.rs` to break the `joints <-> exact_lowering` cycle, and remove the one-line `sculpting.rs::unique_op_id` pass-through wrapper.

- [x] **Lane W2-B (`web/crates/case/**`, `web/crates/ui-shared/**`)**
  - Move `draft_mesh.rs` from `ui-shared/src/viewport_3d/` into `web/crates/case/`, remove pass-through re-exports in `ui-shared/src/viewport_3d/live_preview.rs`, and demote unused `pub` items (`triangulate_simple_polygon`, `BOSS_PROXY_SEGMENTS`).
  - Extract `field_commit` helper in `web/crates/case/src/mechanical_settings/attachments.rs` (+ `architecture.rs` / `exterior_profile.rs`).
  - Deduplicate `CaseBuildControls` and simplify `CasePanelBody` prop-bag in `web/crates/case/src/cad_presentation.rs`.
  - Tighten `ui-shared/src/viewport_3d/bridge.rs` (`top_queries`) and `host/scene.rs` (`Layout` vs `ProceduralLayout`, plus drop dead `"kind": "assembly"` payload field no longer read by `renderer`).

- [x] **Lane W2-C (`cad/core/**`)**
  - Deduplicate 2D region boolean algebra (`merge_regions`, `union`, `difference`, `intersection`) and `StepRabbet` offset loop splitting between `cad/core/src/layered/preview.rs` and `cad/core/src/layered/contours/mod.rs` using a thin generic `RingOps` trait (preserving preview's `None` defer-to-exact semantics with zero lineage cost).
  - Demote unused public export `preview_flat_sheet_mesh` in `cad/core/src/lib.rs` to internal.

- [x] **Wave 2 Merge, Full `check.py`, and Read-Only Review** (0 Blocker / 1 High `SUBTRACT_VIA_DIFFERENCE` fixed / M5 `CasePanelBodyActions` narrow `PartialEq` fixed)

---

## Wave 3 — Structural Body-IR Unification (Partial — Follow-Up Tracked)

- [x] Add `BodyOp::id()` in `contracts/rust/src/case.rs` (deduplicating `op_id` in `cad/core/src/layered.rs`, `core/crates/kernel/src/case/validate_ops.rs`, and `core/crates/mechanical/src/mechanical/compilers/exact_lowering.rs`).
- [x] Add `body_ir_inventory.rs` test over all demo boards & architectures (13 populated vs 143 empty-`ops` bodies).
- [ ] **Deferred follow-up:** Full `BodyOp` cutover requires migrating downstream readers in `core/crates/artifact` (`mechanical_plate.rs`), `core/crates/engine` (`keycaps.rs`), `web/crates/{runtime,case,workspaces}`, and `cad/core/tests/fixtures/*.prepared.json` before `build_regions`/`preview_regions`/`LegacyCutDedup`/`legacy_sections` can be deleted.

---

## Wave 4 — Test Consolidation (3 Parallel Lanes, Post-Wave 3) — DONE

- [x] **Lane W4-A (`cad/core/**`, `renderer/**`)**: Shared IR/op builders in `cad/core/src/test_support.rs`; table-drive `layered/tests.rs`, `export_tests.rs`, `live_preview_tests.rs` (`-888` net LOC).
- [x] **Lane W4-B (`core/crates/mechanical/**`)**: Move duplicated `body()` and architecture fixture builders into `test_support.rs`; table-drive matrices across `edit/tests.rs`, `gasket/tests.rs`, `live_interference/tests.rs`, `compilers/sculpting/tests.rs`, `tests/placement.rs`, `compilers/top_windows/tests.rs` (`-423` net LOC).
- [x] **Lane W4-C (`web/crates/case/**`, `web/crates/runtime/**`, `web/crates/ui-shared/**`, `web/crates/host/**`)**: Remove vacuous default/constant-table/prose tests, consolidate `VirtualDom` inspection helpers across `cad_presentation.rs` and `mechanical_settings/tests.rs`, and tighten `runtime/sources/accepted_mechanical.rs` + `captured_case/*` tests (`-501` net LOC).
- [x] **Wave 4 Merge & Final Full `check.py`**
