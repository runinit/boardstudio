# Case Generation Reliability Wave Plan

End-to-end reliability remediation across Core (`model`, `kernel`, `mechanical`, `engine`), Contracts & CAD (`contracts/rust`, `cad/core`, `cad/wasm`), and Web (`application`, `worker-host`, `host`, `runtime`, `case`, `workspaces`).

## Non-Negotiable Guardrails

1. **Preserve ADRs & Wire Contracts:**
   - Respect [ADR-0015](../../adr/0015-exact-generated-cad-and-mesh-preview-scope.md): `Runtime::generate_current` continues using `CadOperation::Exact` to verify exact STEP validity; preview meshes do not substitute for exact STEP.
   - Respect [ADR-0016](../../adr/0016-export-ownership-is-separate-from-preview-currency.md): keep `with_export_worker` and `ExportStep` cache-miss isolation intact.
   - Keep `CaseBody::pcb_source` serialized as `"pcb_source"` (do not rename serde field name; fixtures depend on it).
   - Keep existing public function signatures in `boardstudio_contracts` (`contracts/rust`) backward-compatible during Wave 1 so parallel lanes compile cleanly.
2. **Safety & Coding Standards:**
   - Preserve `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` in `core/crates/*` and `web/crates/runtime`, and enable it in `cad/core/src/lib.rs` and `cad/wasm/src/lib.rs`.
   - Use `ui_shared::DomEventListener` for UI DOM events (zero new `Closure::wrap` + `.forget()`).
   - Follow [CODING_STANDARDS.md](../../../CODING_STANDARDS.md) — no duplicated logic, no silent error swallowing, real assertions in tests (no `is_ok()`-only smoke checks).
3. **Disjoint File Ownership:** No file may be modified by more than one lane within a wave.
4. **Build Lock:** Worktree delegates run crate-scoped `cargo test -p ...` / `cargo clippy -p ...` under blocking `flock ~/.cache/tmp/boardstudio-build.lock` with `TMPDIR="$HOME/.cache/tmp"`. Full `scripts/check.py` (including `build browser` to refresh `cad/wasm` web package) runs on the coordinator branch in `Pass XD`.

---

## Wave 1: Core, CAD Kernel & Web Pipeline Fixes (3 Parallel Lanes — Codex Sol 6.2 High)

### Lane 1 — Core Mechanical, Kernel, Model & Engine
**Owned paths:** `core/crates/model/`, `core/crates/kernel/`, `core/crates/mechanical/`, `core/crates/engine/`, `core/tests/`

**Targets:**
1. **Truthful `generation_blocked` & readiness (`construction.rs`, `gasket.rs`, `case_readiness.rs`, `validate.rs`, `case.rs`):**
   - Set `result.generation_blocked |= result.diagnostics.iter().any(|d| d.severity == Severity::Error)` at the end of `finalize_assembly` (`construction.rs`) and ensure `OuterGasket::append_hardware` / `apply_mirrors` errors propagate to block generation.
   - In `case_readiness::case_preparation_ready` (`model/src/case_readiness.rs`), require `scene.revision == document.revision`, `readiness.outline`, and non-empty outer `board_contours` even when `configured == true`; tighten `is_case_material_finding_id` to check `id.starts_with("case:") && id.ends_with(":material")`.
   - Reconcile `engine/src/validate.rs` (`validate_case_bodies`) with `kernel/src/case.rs`: validate gasket groove against `wall_thickness` and `wall_height`, plus validate `body.features` and `body.openings`.
   - Enforce `contracts::normalize_case_profile_region` + opening simplicity + mount-outside-holes inside `kernel/src/case.rs` even when `clearance == 0.0`, and check all `hole` vertices (not just `hole.first()`).
2. **Mechanical assembly & split-half correctness (`mechanical.rs`, `part_geometry.rs`, `stack.rs`, `construction.rs`, `gasket.rs`, `gasket/internal.rs`, `clearance.rs`, `inputs.rs`, `pair_findings.rs`):**
   - Union/clip overlapping plate cutouts and foam battery holes via `i_overlay` before emitting `CaseIR` holes (emitting clear diagnostics if cutouts extend outside the plate or leave insufficient web).
   - Run `attach_module_case_geometry` *after* `gasket::generate` (or attach supports/openings onto final `bottom` and `retainer` without `bottom.body.mounts = None` wiping module supports, and include `module.openings` / `profile_openings` / `config.openings` on `retainer`).
   - Fix `sheet_bottom` + `middle_frame` (`construction.rs`): strip `MountKind::Boss` from `middle-frame`, and emit a blocking diagnostic instead of silently swallowing `case::prepare` errors.
   - Compute `support_height` against `floor_z` (`bottom_foam_z.min(battery_z).min(module_floor)`) and skip/diagnose zero-height bosses/spacers cleanly.
   - Fix component-vs-battery Z check (`mechanical.rs:664`) to test against `pcb_bottom` instead of `bottom_foam_z`; validate & Z-flip back-side `profile.openings` (`part_geometry.rs:425-431`).
   - Fix `part_geometry.rs` battery containment edge-crossing check (full polygon/box containment, not corner points only) and align auto-stabilizer defaults with supported stabilizer sizes without overwriting explicit user `units`/`rotation` (`inputs.rs:732-733`).
   - Fix `gasket/internal.rs` default `gasket_travel` vs `compression + tolerance` conflict, use `evaluated_part` in `keycap_envelopes`, verify `contained(&tower, self.outer)`, merge collinear boundary runs when searching for closures, relax saved-closure normal adoption tolerance (`1e-2 mm`), reconcile `hardware.pairs` gasket supports, and guard `gasket::union` (`hole: idx > 0`) + `simple_ring` / zero-length track panics + `OuterGasket` nut pocket floor thickness (`bottom_thickness > 1.8`).
   - Fix `clearance.rs` to read effective pair/shared construction (`effective_inputs`) and fix `inputs.rs:305-312` flipped-author contour mirroring order and `mirrored_half::project_document` consistency in `effective_document` / `author_resolved_gasket_support`.
   - Fix edit-time validation (`mechanical/edit/validation.rs`, `outline_edit/features.rs`): add `<= MAX_COORDINATE_MM`, enforce strict positivity on thicknesses/diameters/heights and `boss_diameter > hole_diameter`, enforce integer bounds on `HardwareQuantity`, reject degenerate/self-intersecting openings, fix `SetProcessThickness` vs dimension validation consistency, and check `board.outline_ids` for duplicate `PartEnvelope`.

**Done condition:** `cargo test -p boardstudio-model -p boardstudio-core-kernel -p boardstudio-core-mechanical -p boardstudio-core-engine -p boardstudio-core --locked` and `cargo clippy` on those crates pass cleanly.

---

### Lane 2 — Contracts & CAD Kernel (`contracts/rust`, `cad/`)
**Owned paths:** `contracts/rust/`, `cad/`

**Targets:**
1. **Lint safety & pre-checks (`cad/core/src/lib.rs`, `cad/wasm/src/lib.rs`, `cad/core/src/layered.rs`):**
   - Enable `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` in `cad/core/src/lib.rs` and `cad/wasm/src/lib.rs`, replacing any unguarded `.unwrap()`/`.expect()` with proper `Result` errors.
   - Complete `layered::check_coordinates` to validate `features`, `openings`, `body.mounts`, `pcb_source`, and Z/height bounds; also guard non-finite coordinates inside `contracts::support_polygon_has_self_intersection`.
   - Run `normalize_case_profile_region` before `SupportPrism` ownership checks so outer-ring errors aren't misattributed to supports.
   - Compute per-mount `hole_low..hole_high` intervals instead of a region-wide max so one tall boss does not drill into unrelated overhanging supports.
2. **2D Contour & Topology Numerical Robustness (`cad/core/src/layered/{contours,topology,brep,pcb}.rs`):**
   - Fix the 5-order epsilon mismatch in `contours::validate`: pass `PlineSelfIntersectOptions { pos_equal_eps: POSITION_EPS, .. }` (`1e-10 mm` instead of default `1e-5 mm`).
   - Snap/merge near-coincident Z heights within a strict Z epsilon (`1e-7 mm`) before creating bands (`layered.rs`).
   - Replace exact `dx * y - dy * x == 0.` collinearity in `topology::partitions()` with a bounded perpendicular distance tolerance (`<= 1e-9 mm`).
   - Canonicalize `Line`-`Circle` and `Circle`-`Circle` intersections (and guard near-parallel line Cramer determinants), pull conical wall partition vertices consistently from `PartitionIndex`, handle opening-clipped cones cleanly or with clear feature-attributed diagnostics, and generalize `proven_coincident` to handle collinearly-split identical boundaries.
   - Add micro-segment cleanup / sliver collapse guards in `contours.rs` and tolerate 1-ULP arc endpoint / full-circle `TAU` precision in `pcb.rs` safely.
   - Enrich error messages across `contracts/rust/src/support_owner.rs`, `contours.rs`, `topology.rs`, `brep.rs`, `tessellation.rs`, and `mesh.rs` with `body_id`, `region_index`, `feature_id`, `z`, and offending coordinates.
3. **Tessellation, STEP Export, Collision & WASM Cache (`cad/core/src/layered/tessellation.rs`, `mesh.rs`, `export/`, `collision_qualification/query.rs`, `cad/wasm/src/model/generated/cache.rs`):**
   - Fix `render_strips` (`tessellation.rs:146-158`) so neither `current.lower` nor `current.upper` is ever merged across a `cap_levels` elevation.
   - Avoid forcing `steps.max(2)` midpoint insertion on micro-arcs whose sagitta is below `f32` precision, decouple concentric inner/outer `effective_radii` step sizing, and add adaptive chord refinement (halving `PROFILE_MESH_TOLERANCE_MM`) when `spade` CDT detects a constraint crossing.
   - Handle `f32` render-precision micro-slivers gracefully in `mesh.rs` / `layered/tessellation.rs` (skip/collapse sub-`f32` render slivers or fall back to `degraded_triangle_normal` for display mesh while keeping `f64` exactness for analysis & STEP).
   - Emit `FACE_OUTER_BOUND` for outer face loops and `ADVANCED_BREP_SHAPE_REPRESENTATION` in `cad/core/src/export/` with finiteness and non-zero normal guards.
   - Fix two-sided slab separation in `collision_qualification/query.rs:418-438`.
   - Fix `cad/wasm/src/model/generated/cache.rs`: never self-evict the newly inserted entry, hash a normalized canonical key (excluding `material_id`/`board_id`, canonicalizing `-0.0` to `0.0`, unifying `scope` between `preview_body` and `analyze_generated_body`).

**Done condition:** `cargo test --manifest-path cad/Cargo.toml --workspace --locked`, `cargo clippy --manifest-path cad/Cargo.toml --workspace --all-targets --locked -- -D warnings`, and `cargo test -p boardstudio-contracts --locked` pass cleanly.

---

### Lane 3 — Application, Worker-Host, Host, Runtime & Case/Export UI
**Owned paths:** `application/`, `web/crates/worker-host/`, `web/crates/host/`, `web/crates/runtime/`, `web/crates/case/`, `web/crates/workspaces/src/export_workspace.rs`

**Targets:**
1. **Worker Host Resilience & Error Reporting (`web/crates/worker-host/src/cad_worker.rs`):**
   - Fix `js_message_or` / `js_error` to extract `Error.name` + `Error.message` from JS `Error` / `WebAssembly.RuntimeError` objects instead of returning generic fallback strings.
   - Add bounded timeouts on `CadWorker::ready()` and `CadWorker::request_frame_with_payloads()`.
   - Call `worker.terminate()` on `fail_all`, `onerror`, timeouts, and WASM traps/panics so poisoned WASM instances are never reused, and ensure `pump_worker` cannot leave `active = true` stuck on unexpected errors.
2. **Runtime & Session Lifecycle (`application/src/session/`, `web/crates/host/src/captured_case.rs`, `web/crates/runtime/src/`):**
   - In `captured_case::prepare_captured_case`, collect `assembly.diagnostics` errors *before* the generic `"mechanical findings block case generation"` fallback; pass the resolved document consistently into `target_case_findings_are_clear`.
   - In `runtime/exports.rs`, stop closing `workers.cad_worker` on `CadJobError::Blocked` or `CadJobError::Stale` (close/terminate only on worker crash/timeout/transport/WASM-trap errors).
   - In `runtime/export_bytes.rs`, mirror `board_contours` for flipped physical instances in `Runtime::step_bytes` so authored STEP matches Case preview.
   - In `application/src/session/{mod,persistence}.rs`, reset `model.generation = GenerationStatus::Idle` on project open, board/instance navigation, and document commits.
   - In `case_generation_lifecycle.rs` & `export_workspace.rs`, emit `DirtySlices::PREVIEWS` on lazy `CadScene` rebind (or sync `ExportWorkspace` with `runtime.cad_scene()`), include `board_references` / imported PCB state in `physical_case_fingerprint`, and clear `AutomaticCaseGeneration.attempted` if `start_generation` is rejected/unadmitted.
3. **Case UI Admission, Reactivity, Soft-Locks & Diagnostics (`web/crates/case/src/`):**
   - Align `case_generation_admission::is_ready` with `captured_case::target_case_findings_are_clear` (`Err` when `!configured` falls back to `authored_case_geometry_ready`).
   - Gate `MechanicalSettingsState.generation_ready` on `!resolution.generation_blocked` and zero `Severity::Error` diagnostics (`mechanical_settings.rs`).
   - Fix `InitializeClosures` `Saving -> Saved` soft-lock (`mechanical_settings.rs`) and surface + allow retry when `load_mounting_hole_definition()` fails.
   - Fix Setup Guide and Inspector `"Include a battery"` toggle (`mechanical_settings.rs:956-959, 1166`) so it disables on `HardwareTransport::Wireless` with a clear explanation instead of inviting a guaranteed Core error.
   - Align `mechanical_rules.rs`, `mechanical_profiles.rs`, and `case_body_edit.rs` mins/maxes/steps with Core (`> 0.0` mins, `>= 0.1` process thickness, integer quantity, sane upper bounds).
   - Fix `CasePanelBody` memoization (`cad_presentation.rs`) so `native_case_preview`, `model_delivery_tick`, and debounced `case_gesture_preview` always re-render; remove `preview_only` from `CaseViewport`'s `key` so camera & keycaps survive first generation; display actual `native_case_preview_error()` reason; keep Cancel scoped to the active job without permanently disabling Live Preview; clear `feedback` on project/scope switch and successful edits; clear `"Saving body mount position…"` after synchronous commit (`case_viewport/gesture.rs`) and report early `commit_edit` errors (`case_controller.rs`); key `PairRowControls`/`PairLinkControls` local signals by `(instance_id, feature_id)`; extend `on_show_mechanical_finding_handler` (`workspace.rs`) to target gasket/opening/battery/profile/pair diagnostics.

**Done condition:** `cargo test -p boardstudio-application -p boardstudio-web-worker-host -p boardstudio-web-host -p boardstudio-web-runtime -p boardstudio-web-case -p boardstudio-web-workspaces --locked` and `cargo clippy` (native + `wasm32-unknown-unknown`) pass cleanly.

---

## Pass XD & Mandatory Opus Review (Wave 1 Closeout)
1. Merge Lane 1, Lane 2, and Lane 3 into `review/case-generation-reliability` and immediately `git worktree remove` each merged worktree.
2. Run `cargo fmt --all --check`, `python3 scripts/check.py build` (rebuilds `cad/wasm` web package!), `python3 scripts/check.py repo tooling`, and `python3 scripts/check.py`.
3. Launch 1 read-only review delegate (`claudeAgent` / `claude-opus-5-5`, `effort: "high"`, `isolation: "shared"`) auditing the merged Wave 1 diff against `CODING_STANDARDS.md`, `DESIGN.md`, and ADR-0015/0016.
4. Fix all Blocker, High, and Medium findings directly in the coordinator thread.

---

## Wave 2: Adversarial & Integration Verification Matrix + Final Gate
1. Add comprehensive regression & adversarial tests across:
   - `cad/core/tests/layered_case.rs` (splayed/rotated outlines, dense fillets, `1e-9..1e-4 mm` grazing cutouts, `1e-15..1e-6 mm` Z-bands, collapsing/splitting cavities, `ConicalSeat` + openings, STEP round-trip with `FACE_OUTER_BOUND`).
   - `core/tests/mechanical_integration/` (matrix of `MechanicalMount` × `BottomStyle` × `middle_frame` × `integrated_plate_frame` × `battery` × `bottom_foam == 0.0` × `flipped` split halves asserting `!generation_blocked` implies `case::prepare` + `cad::build_case` + `cad::mesh_profile` + `cad::export_step` succeed).
   - `web/crates/{case,runtime,worker-host}` native tests (admission parity, `CadJobError::Blocked` preserves worker, `InitializeClosures` `Saving -> Saved`, `CasePanelBody` preview updates, `js_message_or` JS `Error` extraction, timeout & terminate behavior, `Session` generation reset).
2. Run full `python3 scripts/check.py` (including `build`, `lint`, `test`, `browser`, `release`), run a final read-only **Claude Opus 5.5** (`effort: "high"`, `isolation: "shared"`) review, fix any findings, update this plan's status, and commit.

## Progress Tracker
- [x] Wave 1 Lane 1 (`core`)
- [x] Wave 1 Lane 2 (`contracts` + `cad`)
- [x] Wave 1 Lane 3 (`application` + `web`)
- [x] Wave 1 Pass XD merge + `scripts/check.py` + Opus Review + Coordinator fixes (`f8580e21`)
- [x] Wave 2 Adversarial test matrix + Final `scripts/check.py` + Final Opus Review + Final fixes (`a0889321` + B1/Plate gasket/Low fixes)
