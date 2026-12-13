# Track 4: `mechanical-base` & `cad/core` De-Bloat, Crate Boundary Cleanup & Kernel Deduplication

| Field | Value |
| --- | --- |
| **Campaign** | BoardStudio Case Simplification (Track 4 of 4) |
| **Base Commit** | `1e3125e00` (after Tracks 1–3; originally authored against `c52789b3c`) |
| **Branch** | `dev` |
| **Status** | **Done** (code HEAD `1d5b06023`; all waves 4A–4D, Opus 5.5 review fixes, `check_reduction.py`, and `check.py --with-case-live` green) |
| **Owned Crates** | `core/crates/modules` (new), `core/crates/electronics` (new), `core/crates/kernel`, `core/crates/mechanical-base`, `core/crates/mechanical-compilers`, `core/crates/mechanical`, `core/crates/artifact`, `core/crates/engine`, `contracts/rust`, `cad/core`, `cad/wasm`, plus import rewires in `core`, `web/crates/{pcb,workspaces,runtime}` |
| **Prerequisites & Cross-Track Seams** | **Recommended after Track 1 (`01-bodyop-ir-cutover.md`) and Track 2 (`02-enclosure-architecture-model-cutover.md`), and coordinated with Track 3 (`03-unified-live-preview.md`).** Wave `4A` (evicting `modules`/`electronics` + `cad/core` `brep3d` & `FxHasher` dedup) has **zero semantic dependency** on Tracks 1–3 and can run independently. Wave `4B`/`4C` interact cleanly with Track 2 (`EnclosureArchitecture` dispatch in `resolve.rs`, `stages.rs`, `compilers.rs`) and Track 3 (`live_interference` imports from `gasket::*` and `outline_prep::build_keepouts`). Wave `4D` interacts with Track 1 on `cad/core/src/layered/build.rs` (if Track 1 has already deleted the legacy `CaseFeature` path, `validate_blind_pocket_containment` is already gone and only `validate_blind_ops_stock` / `validate_blind_ops_preview` remain; if Wave `4D` runs before Track 1, preserve legacy `blind_seats` drill clipping while moving roof-thickness enforcement to `dfm.rs`). |

---

## 1. Executive Summary & Crate Boundary Goals

At `c52789b3c`, `boardstudio-core-mechanical-base` has grown into a **36,738-line (26,993 prod code LOC)** catch-all crate mixing four unrelated domains:
1. **Non-case domains (5,900 raw / 5,329 prod LOC):** mounted daughterboard modules (`modules/**`), electrical circuit planning (`electrical/**`, `electrical_peripherals.rs`), and keymap compilation (`keymap.rs`). Because these live inside `mechanical-base`, `boardstudio-mechanical-worker` transitively compiles electrical/keymap logic it never calls, `boardstudio-core-artifact` depends on `mechanical-base` solely for `modules`, and `web/crates/workspaces` depends on `mechanical-base` solely for `electrical`.
2. **The entire gasket compiler subsystem (11,117 raw / 8,819 prod LOC):** `mechanical/gasket/**` lives *below* `mechanical-compilers`, forcing a cyclic function-pointer callback hack (`ResolveAuthorAssembly<'a>` in `inputs.rs:78` and `gasket/internal.rs:30`), 270+ gasket leaks across generic stages (`CompiledEnclosure`, inverted `gasket: bool` flags in `ports.rs`, unconditional `validate_gasket_motion` in `construction.rs`, `early_gbo`/`prior_blocked` in `resolve.rs`, `MechanicalAssembly` staging shuffles in `compilers/gasket.rs`), and duplicated closure screw/blocker/alignment-lip/fit-failure logic.
3. **Duplicated 2D geometry & throwaway resolver churn:** 5+ scattered copies of `outer_rings`, `as_ccw`, `non_zero_union`/`difference`, `clip_half_plane`, `compass_side`, `ring_edges`, and `body_z_span`; a dead `is_monolithic_tray` branch and redundant `build_keepouts` pass in `BezelProbe` (`stages.rs:43-135`); and a throwaway `MechanicalResolver` in `pcb_tab_obstacles` (`outline_prep.rs:281-313`).
4. **Keyboard domain rules leaked into the `cad/core` geometry kernel:** `cad/core/src/layered/build.rs:18-173` and `preview/ops.rs:557-610` encode `MIN_BLIND_ROOF_MM = 1.5`, `MIN_MAGNET_BLIND_WALL_MM = 1.0`, `BodyRole::TopCase`/`BottomCase`, and `FeatureSemantic::MagnetRail`/`MagnetPocket`, paying for **two redundant full 2D stock sweeps** on every build and preview. Meanwhile `brep3d/chamfer.rs:78-97` and `preview/chamfer.rs:84-94` hardcode a *"sloped typing-wedge underside cap"* heuristic, `brep3d` duplicates 6 geometric helpers across `chamfer.rs`, `cross_bore.rs`, `sloped_pocket.rs`, and `preview/chamfer.rs`, and `cad/wasm/src/model/feature_edges.rs:14-64` re-implements `FxHasher` already present in `cad/core/src/layered/brep.rs:31-148`.

### Before vs. After Crate Size & Structural Targets

| Crate | Current (`c52789b3c`) Raw / Prod Code LOC | Target Post-Track 4 Raw / Prod Code LOC | Structural Outcome |
| --- | --- | --- | --- |
| `boardstudio-core-modules` *(new)* | — | ~3,840 / ~3,620 | Pure mounted-module placement, occupancy, circuit ownership, preview; zero `mechanical` dependency (uses `kernel::case::plate_case_ir`). |
| `boardstudio-core-electronics` *(new)* | — | ~2,060 / ~1,710 | Electrical resolver, peripherals, keymap; **completely off the mechanical & `mechanical-worker` compile graph**; builds in parallel with all mechanical crates. |
| `boardstudio-core-mechanical-base` | 36,738 / 26,993 (64 files) | ~18,900 / ~12,200 (~30 files) | **-55% prod LOC**; pure case primitives (profiles, rules, datums, keepouts, clearance, joints, DFM, ports, placement, exact lowering). Zero `gasket/**`, zero `ResolveAuthorAssembly`, zero `electrical`/`keymap`/`modules` code. |
| `boardstudio-core-mechanical-compilers` | 13,101 / 6,995 (28 files) | ~22,200 / ~14,100 (~44 files) | Owns all enclosure architecture compilers including `gasket/**` and pair-linked `inputs`; deletes bespoke gasket hardware/blocker/lip/fit-failure duplication and `ResolveAuthorAssembly`. |
| `cad/core` (`src/layered/**`) | 20,094 / 12,636 (37 files) | ~19,500 / ~12,100 (37 files) | **100% domain-agnostic geometry kernel**: zero `MIN_BLIND_ROOF_MM`/`MIN_MAGNET_BLIND_WALL_MM`, zero `BodyRole::TopCase`/`BottomCase` roof rules, zero `MagnetRail`/`MagnetPocket` stock re-sweeps, zero typing-wedge chamfer heuristics; unified `brep3d::geom`. |
| `cad/wasm` | 8,287 / 3,718 (22 files) | ~8,230 / ~3,665 (22 files) | Reuses `boardstudio_cad::fx_hash` instead of duplicate `FxHasher`. |

---

## 2. Verified Current-State Inventory (`c52789b3c`)

All file paths, line numbers, code-line counts (using `docs/plans/clean-slate-reduction/check_reduction.py`'s exact non-comment/non-blank classifier), and dependency edges below were verified directly against `c52789b3c`.

### 2.1 Crate Size Breakdown (`*.rs` under `src/`)

| Bucket | Files | Raw LOC | Prod Code LOC | Test Code LOC |
| --- | ---: | ---: | ---: | ---: |
| `core/crates/mechanical-base/src/modules*` | 7 | 3,840 | 3,619 | 96 |
| `core/crates/mechanical-base/src/{electrical*,keymap.rs}` | 8 | 2,060 | 1,710 | 269 |
| `core/crates/mechanical-base/src/mechanical/gasket*` | 17 | 11,117 | 8,819 | 1,419 |
| `core/crates/mechanical-base/src/` (core mechanical remainder) | 32 | 19,721 | 12,845 | 4,842 |
| `core/crates/mechanical-compilers/src/` | 28 | 13,101 | 6,995 | 5,107 |
| `core/crates/mechanical/src/` | 45 | 31,826 | 10,167 | 19,365 |
| `cad/core/src/` (total) | 100 | 39,614 | 24,507 | 12,404 |
| `cad/core/src/layered/` (subset) | 37 | 20,094 | 12,636 | 6,056 |
| `cad/wasm/src/` | 22 | 8,287 | 3,718 | 3,925 |

### 2.2 Non-Case Domain Coupling Audit

| Domain | Files in `mechanical-base/src/` | Internal Dependencies | Every Workspace Consumer |
| --- | --- | --- | --- |
| `modules` | `modules.rs` (69), `modules/{circuit.rs (368), electrical.rs (730), host_connector.rs (401), occupancy.rs (967), placement.rs (1081), preview.rs (224)}` | `boardstudio-model`, `boardstudio-contracts`, `boardstudio-core-kernel` (`case`, `geometry2d`), `boardstudio-core-kicad-source` (`preview::footprint_surfaces` at `placement.rs:534`), and **only one `mechanical` symbol**: `plate_case_ir` (`preview.rs:71,97`, `occupancy.rs:484,520,610`), which uses only `boardstudio_contracts::{CaseIR, CaseBody, CaseKind, Contour}`! Test helper: `test_support::rect_points` (`occupancy.rs:874`). | `mechanical-base` (`outline_prep.rs:197`, `resolver.rs:198,633,642`), `mechanical-compilers` (`construction.rs:39`), `artifact` (`lib.rs:7`, `artifact/mod.rs:40`, `artifact/kicad/output.rs:56,985`), `engine` (`lib.rs:13`, `dispatch.rs:163,164,1113`, `validate.rs:497,500`, `apply/mod.rs:130-159`), `electrical_peripherals.rs:167`, `electrical/resolver.rs:408,679`. |
| `electrical` + `electrical_peripherals` | `electrical.rs` (13), `electrical/{allocation.rs (145), discovery.rs (212), helpers.rs (119), materialize.rs (207), resolver.rs (730)}`, `electrical_peripherals.rs` (213) | `boardstudio-model` (`model`, `electrical`, `electrical_profiles`, `electrical_jumpers`, `electrical_peripherals`), `boardstudio-core-kernel` (`hash::sha256_hex`, `inputs`), `modules::{host_requirements, connection_findings, connection_locks}`, `serde`. Test helper: `test_support::*` (`electrical_peripherals.rs:175`). **Zero `mechanical` dependency.** | `engine` (`lib.rs:6`, `dispatch.rs:211-370,787,952`, `apply/document.rs:33,45`, `edit_tests.rs:494-571`), `core` (`lib.rs:14`), `web/crates/runtime` (5 files: `runtime.rs:31`, `firmware_request_adapter.rs:468`, `pcb_handoff.rs:10`, `firmware_position_projection.rs:3,222,296`, `runtime/export_bytes.rs:595`), `web/crates/pcb` (7 files: `workspace.rs:17`, `pcb_wiring.rs:7`, `pcb_wiring/{pins.rs:4,mode.rs:11,budget.rs:3,board_actions.rs:1,connections.rs:2}`), `web/crates/workspaces` (2 files: `encoder.rs:3`, `setup/controller/wiring.rs:3`). |
| `keymap` | `keymap.rs` (421) | `boardstudio-model` (`model`, `keymap`), `boardstudio-core-kernel` (`inputs`), `electrical_peripherals::describe` (`keymap.rs:71,150`). **Zero `mechanical` dependency.** | `engine` (`lib.rs:11`, `dispatch.rs:114,428,782`, `apply/mod.rs:165`, `firmware.rs:171,176,638`, `keycaps/edits.rs:125`). |

**Key Cargo DAG findings:**
- Root `Cargo.toml:7` already has `"core/crates/*"` in `[workspace].members`, so new crates under `core/crates/{modules,electronics}` join the workspace automatically with zero manifest warnings.
- `core/crates/artifact/Cargo.toml:18` depends on `boardstudio-core-mechanical-base` **exclusively** for `modules` (`artifact/src/lib.rs:7`). Evicting `modules` removes `artifact -> mechanical-base`.
- `web/crates/workspaces/Cargo.toml:11` depends on `boardstudio-core-mechanical-base` **exclusively** for `electrical` (`encoder.rs:3`, `setup/controller/wiring.rs:3`) plus one dev-test call (`demo_projects/tests.rs:208`, where `boardstudio_core` is already in `[dev-dependencies]`). Evicting `electronics` removes `web-workspaces -> mechanical-base`.
- `web/crates/worker-host/Cargo.toml` (`features = ["mechanical"]`, used by `boardstudio-mechanical-worker`) currently pulls `electrical`, `electrical_peripherals`, and `keymap` into the mechanical worker WASM build purely because they sit in `mechanical-base`. Splitting `boardstudio-core-modules` and `boardstudio-core-electronics` removes all three from `mechanical-worker` completely.
- `boardstudio-core-mechanical-base` still depends on `boardstudio-core-kicad-source` for `builtin_profile` (`mechanical/types.rs:145`) and `boardstudio-footprints` for `top_interfaces` (`mechanical/part_stack.rs:23`).

### 2.3 Gasket Coupling, Cyclic Callbacks & Compiler Duplication Audit

| Defect | Exact Verified Site(s) | Impact |
| --- | --- | --- |
| Cyclic callback hack | `mechanical-base/src/mechanical/inputs.rs:78,111,335,499,517,556,572`; `gasket/internal.rs:30`; `gasket/shared.rs:1024`; `mechanical-compilers/src/inputs.rs:4,43` | `ResolveAuthorAssembly<'a> = &'a dyn Fn(&ProjectDoc, &[Contour]) -> MechanicalAssembly` exists solely because `gasket/**` and pair-linked `inputs` sit below `mechanical-compilers::resolve::resolve`. |
| Reverse imports from `mechanical-base` into `gasket` | `datums.rs:65,287` & `stack.rs:172` (`INTERNAL_GASKET_TRAVEL`); `outline_prep.rs:78` (`is_gasket_tab_definition`); `ports.rs:300,750,762,777` (`case_finding`); `placement.rs:3` (`ring_edges`); `inputs.rs:386` (`on_tracks`) | Only **4 tiny non-gasket primitives** (`INTERNAL_GASKET_TRAVEL`, `is_gasket_tab_definition`, `case_finding`, `ring_edges`) plus `inputs.rs:386` (which moves up with `gasket`) block moving all 11.1k LOC of `gasket/**` out of `mechanical-base`! |
| Orphan-rule `impl MechanicalResolver` inside gasket | `gasket/internal/motion/validation.rs:1032-1056` (`validate_gasket_motion`), called unconditionally at `mechanical-compilers/src/construction.rs:32` | Leaks gasket validation into generic Stage 4 finalization for every architecture. |
| Inverted `gasket: bool` port flags | `ports.rs:822,838` (`apply_extra_ports` splits multi-body ports **only if `gasket`**) vs `ports.rs:999,1007,1032` (`fit_openings` refits extended walls if `gasket`, skips seam-splitting **if `!gasket`**); plumbed through `resolve.rs:458,482,490` | Confusing inverted boolean across two functions because `resolve.rs:415-416` concatenates `extra_ports` into `all_auto_ports`. |
| `MechanicalAssembly` staging shuffle & gasket fields on `CompiledEnclosure` | `compilers/shared.rs:43-46` (`gasket_supports`, `gasket_tracks`, `closure_sites`, `magnetic_rails`); `compilers/gasket.rs:30-37,111-146` (`empty_assembly` + `mem::take` in + destructure out); `resolve.rs:428-431,744-764` (`prior_blocked`); `resolve.rs:165-217` (`early_gbo`) | Forces generic `CompiledEnclosure` and `CompileContext` to carry gasket-only fields and `MechanicalAssembly` staging glue. |
| Bespoke gasket closure screw hardware & dummy `""` receiver joints | `gasket/internal/styles.rs:10-145` (hand-builds `bore:*`, `head:*`, `tap/insert:*`, `tap/insert-lead:*`, and `generated_hardware`); `compilers/gasket.rs:77-92` (emits `closure_joint(..., receiver_body_id: "", ...)` purely for PCB drill requirements) | Duplicates `joints::compile_joints` (`joints.rs:375-535`) and forces `JointSpec::receiver_body_id == ""` hack. |
| Duplicated `BlockerSpec` keycap window builder | `compilers/two_piece.rs:169-286` (`blocker_windows` + `erode_windows`) vs `gasket/internal.rs:225-248` (inline `expanded_outline` + `Intersect` + `subtract_polygon`) | Two divergent implementations of `BlockerSpec` windowing (gasket copy lacks `min_web` bridge erosion). |
| Duplicated alignment-lip / `StepRabbet` staging | `compilers/shared.rs:124-195` (`alignment_lip_op`, `alignment_rabbet_op`, `emit_alignment_lip_ops`) vs `compilers/two_piece.rs:1153-1404` vs `compilers/gasket.rs:161-388` (`exact_shell_ops_for_lip_step`) | Duplicated dimension/wall/height checks and rabbet ring setup. |
| Duplicated receiver hardware sizing | `compilers/mounts.rs:61-99` (`receiver_hardware`) vs `mechanical-base/src/mechanical/joints.rs:118-140,210-254` (`JointHardwareSpec::default_for_hole`, `seat_semantic_for_body`, `screw_thread_diameter`, `pilot_diameter`) | Two independent implementations mapping `hole_diameter` + `PlateMethod` + `ManufacturingProcessProfile` to `HeatSetInsert` vs `TappedHole` and pilot diameters. |
| Duplicated `FitFailure` enums & region-matching loops | `gasket/internal/planning.rs:132-164,860-965` (`SupportFitFailure`, `resolve_slot`) vs `gasket/internal/magnetic_rails.rs:24-61,415-560` (`RailFitFailure`, region lookup, fallback anchor `rem_euclid(1.0)`/`0.5`, outline-key staleness, `fit_error` formatting) | Near-identical perimeter-fit failure enums, fallback-anchor handling, and region-matching loops (~250 duplicated prod LOC). |
| Dead tautology bug | `gasket/shared.rs:726-731`: line 726 returns `false` if `part_id.is_empty()`, then line 730 evaluates `canonical.starts_with("gasket-tab/") \|\| canonical != part_id \|\| !part_id.is_empty()` | `!part_id.is_empty()` is unconditionally `true`, making the prefix and mirrored-wrapper checks dead code! |

### 2.4 Duplicated 2D Geometry Helpers & Throwaway Resolver Churn

| Helper / Pattern | Verified Duplicate Sites | Canonical Target |
| --- | --- | --- |
| `outer_rings` | `gasket/shared.rs:774`, `compilers/two_piece.rs:45`, plus inline `.iter().filter(\|c\| !c.hole).cloned().collect()` across `foam.rs`, `placement.rs`, `resolver.rs`, `exact_lowering.rs`, `compilers/{shared,gasket,two_piece,top_windows,attachments,mounts}.rs` | `boardstudio_core_kernel::geometry2d::outer_rings` |
| `as_ccw` / CCW winding | `compilers/top_windows.rs:579`, `compilers/two_piece.rs:265-268`, `gasket/shared.rs:75-89` | `boardstudio_core_kernel::geometry2d::as_ccw` / `contour_to_oriented_path` |
| `non_zero_union` / `non_zero_difference` / `profile_overlay` | `gasket/shared.rs:57` (`union`), `compilers/shared.rs:868-883` (`profile_overlay`, `intersection`, `difference`), `gasket/internal/motion.rs` (11 overlay sites), `compilers/two_piece.rs` (7 sites) | `boardstudio_core_kernel::geometry2d::{non_zero_union, non_zero_difference, overlay_contours}` |
| `clip_half_plane` | `gasket/shared.rs:1281` | `boardstudio_core_kernel::geometry2d::clip_half_plane` |
| `compass_side` | `gasket/shared.rs:788` | `boardstudio_core_kernel::geometry2d::compass_side` |
| `ring_edges` | `gasket/shared.rs:748` (also imported at `placement.rs:3`), `mechanical_checks.rs:406` | `boardstudio_core_kernel::geometry2d::{ring_edge_lengths, ring_edge_segments}` |
| `body_z_span` | `datums.rs:79-88` (canonical `Option<(f64, f64)>`), `joints.rs:84-92` (`receiver_stock`), `construction.rs:119-125` (inline in `part_descriptor_for_body`), `dfm.rs:814-818` (inline), `mechanical/tests/cross_section.rs:14-21` | `mechanical_base::mechanical::datums::{body_z_span, body_z_span_or_zero}` |
| `BezelProbe` dead branch & redundant pass | `mechanical-compilers/src/stages.rs:43-135`: line 65 requires `!monolithic_tray`, making `else if compilers::is_monolithic_tray(resolver.config)` at line 100 **unreachable dead code**; lines 105-115 instantiate a throwaway `MechanicalResolver` and re-run full `prepare_placement` -> `build_keepouts` (re-executing `collect_part_geometry`, `modules::resolve_modules`, `collect_module_and_hardware`) even though only `frame_contours` changed. | Split `outline_prep::build_keepouts` into `build_base_keepouts` + `apply_frame_ports`; `BezelProbe` reuses base keepouts and only re-runs `ports::openings` on `expanded_frame`. |
| `pcb_tab_obstacles` throwaway resolver | `mechanical-base/src/mechanical/outline_prep.rs:281-313`: allocates `empty_assembly` + throwaway `MechanicalResolver` just to harvest `keepouts`, `profile_openings`, and `auto_openings` (discarding `result`). | Factor `collect_keepouts_and_ports` onto a lightweight sink (`&mut Vec<Finding>`) so `pcb_tab_obstacles` builds no `MechanicalResolver` or `empty_assembly`. |

### 2.5 `cad/core` Domain Leaks & `brep3d` / `FxHasher` Duplication Audit

| Leak / Duplicate | Exact Verified Site(s) | Resolution |
| --- | --- | --- |
| Blind receiver & magnet pocket roof checks in `cad/core` | `cad/core/src/layered/build.rs:18-173,358-390,1158` (`MIN_BLIND_ROOF_MM = 1.5`, `MIN_MAGNET_BLIND_WALL_MM = 1.0`, `is_blind_receiver_semantic`, `min_blind_roof_for_semantic`, `validate_blind_pocket_containment`, `blind_magnet_op_roof`, `bands_cover_profile_span`, `validate_blind_ops_stock`) + `cad/core/src/layered/preview/ops.rs:4,514-610` (`preview_bands_cover_span`, `validate_blind_ops_preview`) | Move all blind roof/floor/containment policy rules (`1.5 mm` insert/tap, `1.0 mm` magnet rail/pocket, `BodyRole::TopCase`/`BottomCase` directional backing, multi-region `BodyOp` stock containment) upstream into `core/crates/mechanical-base/src/mechanical/dfm.rs`. Delete both redundant 2D stock sweeps from `cad/core`. Migrate domain-policy test cases from `cad/core/src/layered/tests.rs:1855-1897,2180-2288` & `layered_preview.rs:403-866` to `core/crates/mechanical/src/mechanical/tests/dfm_tests.rs`. |
| Typing-wedge underside chamfer heuristic | `cad/core/src/layered/brep3d/chamfer.rs:78-97` (`// Prefer a sloped typing-wedge underside cap when present.`, `n.z < -0.5 && n.x.hypot(n.y) > 1e-4`) and `cad/core/src/layered/preview/chamfer.rs:84-94` (identical heuristic) | Add optional `target_normal: Option<Vec3>` to `BodyOp::PerimeterChamfer` in `contracts/rust/src/case.rs:385-391`. `compilers/sculpting/chamfers.rs:123` emits the exact `SlopedUnderside` outward normal when tilting; `cad/core` performs purely geometric cap matching (`n.dot(target_dir) > 1.0 - 1e-4` when `Some`, horizontal `±Z` when `None`). |
| `brep3d` geometric primitive duplicates | `z_on_plane` (`brep3d/chamfer.rs:166`, `preview/chamfer.rs:28`); `orthonormal_frame` (`brep3d/geom.rs:9`, `preview/chamfer.rs:36`); `parity_inside` (`brep3d/sloped_pocket.rs:305`, `brep3d/cross_bore.rs:474`); `segment_distance` / `segment_dist_2d` (`brep3d/sloped_pocket.rs:176`, `brep3d/cross_bore.rs:657`); `face_z_range` (`brep3d/sloped_pocket.rs:390`); 2D polyline distance & crossing (`sloped_pocket.rs:161-304`); `Face` hole-insertion loops (`sloped_pocket.rs:892`, `cross_bore.rs:350,370`, `brep3d/geom.rs:222-229`) | Consolidate all shared primitives into `cad/core/src/layered/brep3d/geom.rs` (with `pub(in crate::layered)` visibility so both `brep3d::*` and `preview::*` call the single source of truth). |
| Duplicate `FxHasher` | `cad/core/src/layered/brep.rs:31-148` (`FxHasher`, `FxHashMap`, `FxHashSet`, `fx_map_with_capacity`, `fx_set_with_capacity`) vs `cad/wasm/src/model/feature_edges.rs:14-64` (`FxBuildHasher`, `FxHasher`) | Export `pub mod fx_hash` (or re-export from `cad/core/src/lib.rs`) using `brep.rs`'s zero-dependency `FxHasher`; delete `feature_edges.rs:14-64` and use `boardstudio_cad::fx_hash::fx_map_with_capacity`. |

---

## 3. Target Crate DAG & Module Ownership Map

### 3.1 Crate Dependency DAG: Before vs. After

#### Before (`c52789b3c`)

```mermaid
flowchart TD
  contracts["boardstudio-contracts"]
  model["boardstudio-model"]
  kernel["boardstudio-core-kernel"]
  kicad["boardstudio-core-kicad-source"]
  mechbase["boardstudio-core-mechanical-base (36.7k LOC: mechanical + gasket + modules + electrical + keymap)"]
  compilers["boardstudio-core-mechanical-compilers (13.1k LOC)"]
  mech["boardstudio-core-mechanical (31.8k LOC)"]
  artifact["boardstudio-core-artifact"]
  engine["boardstudio-core-engine"]
  worker["web/worker-host (mechanical-worker)"]
  pcb["web/crates/pcb"]
  ws["web/crates/workspaces"]

  model --> contracts
  kernel --> model
  kicad --> kernel
  mechbase --> kernel
  mechbase --> kicad
  compilers --> mechbase
  compilers -. "ResolveAuthorAssembly callback hack" .-> mechbase
  mech --> compilers
  mech --> mechbase
  artifact --> mechbase
  artifact --> compilers
  engine --> mech
  engine --> artifact
  worker --> compilers
  worker --> artifact
  pcb --> mechbase
  ws --> mechbase
  ws --> compilers
```

#### After Track 4

```mermaid
flowchart TD
  contracts["boardstudio-contracts"]
  model["boardstudio-model"]
  kernel["boardstudio-core-kernel (plate_case_ir + unified geometry2d)"]
  kicad["boardstudio-core-kicad-source"]
  modules["boardstudio-core-modules (3.8k LOC: modules/**)"]
  electronics["boardstudio-core-electronics (2.1k LOC: electrical + peripherals + keymap)"]
  mechbase["boardstudio-core-mechanical-base (~18.9k LOC: pure case primitives + blind-pocket DFM)"]
  compilers["boardstudio-core-mechanical-compilers (~22.2k LOC: all compilers + gasket/** + pair inputs)"]
  mech["boardstudio-core-mechanical (edits + live_interference + tests)"]
  artifact["boardstudio-core-artifact"]
  engine["boardstudio-core-engine"]
  worker["web/worker-host (mechanical-worker: NO electrical/keymap!)"]
  pcb["web/crates/pcb"]
  ws["web/crates/workspaces (NO mechanical-base!)"]

  model --> contracts
  kernel --> model
  kicad --> kernel
  modules --> kernel
  modules --> kicad
  electronics --> kernel
  electronics --> modules
  mechbase --> kernel
  mechbase --> kicad
  mechbase --> modules
  compilers --> mechbase
  compilers --> modules
  mech --> compilers
  mech --> mechbase
  artifact --> modules
  artifact --> compilers
  engine --> electronics
  engine --> modules
  engine --> mech
  engine --> artifact
  worker --> compilers
  worker --> artifact
  pcb --> electronics
  pcb --> mechbase
  ws --> electronics
  ws --> compilers
```

### 3.2 Compile-Time & Incremental Rebuild Benefits

1. **Parallel compilation of electronics & mechanical stacks:** `boardstudio-core-electronics` compiles concurrently with `boardstudio-core-mechanical-base`, `boardstudio-core-mechanical-compilers`, `boardstudio-core-mechanical`, and `boardstudio-core-artifact`.
2. **Zero invalidation from electrical/keymap edits into mechanical/case/worker crates:** Editing `electrical/**`, `electrical_peripherals.rs`, or `keymap.rs` no longer recompiles `mechanical-base`, `mechanical-compilers`, `mechanical`, `artifact`, `web/crates/parts`, `web/crates/case`, or `boardstudio-mechanical-worker`.
3. **Smaller `mechanical-worker` WASM graph:** `boardstudio-mechanical-worker` drops `electrical`, `electrical_peripherals`, and `keymap` from its dependency closure entirely.
4. **Faster `mechanical-base` edits:** Removing 17k raw LOC (`modules`, `electronics`, `gasket`) cuts `mechanical-base` in half, accelerating inner-loop `cargo check`/`cargo test` on case foundation edits and `web/crates/parts` + `web/crates/pcb` rebuilds.

### 3.3 Public Re-Export Strategy (Zero Churn for External & Test Callers)

| Crate | Re-Export Policy |
| --- | --- |
| `boardstudio-core-kernel` | Exports `case::plate_case_ir` and unified `geometry2d::{outer_rings, as_ccw, non_zero_union, non_zero_difference, overlay_contours, clip_half_plane, compass_side, ring_edge_lengths, ring_edge_segments}`. |
| `boardstudio-core-modules` | Exports `pub mod modules;` (and top-level re-exports matching the old `mechanical_base::modules::*` API), `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]`. |
| `boardstudio-core-electronics` | Exports `pub mod electrical; pub mod electrical_peripherals; pub mod keymap;`, `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]`. |
| `boardstudio-core-mechanical-base` | Keeps `pub use boardstudio_core_kernel::case::plate_case_ir;` under `mechanical::profiles` & `mechanical::plate_case_ir`. Drops `modules`, `electrical`, `electrical_peripherals`, `keymap`, and `mechanical::gasket`. |
| `boardstudio-core-mechanical-compilers` | Owns `pub mod gasket;` and `pub mod inputs;` and re-exports both under `mechanical::{gasket, inputs, effective_inputs, ...}` so `boardstudio-core-mechanical` and `web/crates/case` keep `mechanical::gasket::*` and `mechanical::inputs::*` intact! |
| `boardstudio-core-mechanical` | Re-exports `mechanical::*` (including `compilers::gasket` and `compilers::inputs`). **Drops** non-case re-exports (`electrical`, `electrical_peripherals`, `keymap`, `modules`). |
| `boardstudio-core-engine` & `boardstudio_core` | Re-export `pub use boardstudio_core_electronics::{electrical, electrical_peripherals};` so `boardstudio_core::electrical` and `boardstudio_core_engine::electrical` stay 100% backward compatible for tests, examples, and runtime callers. |

### 3.4 Exact Contract Changes (`contracts/rust` & `cad/core`)

1. **`contracts/rust/src/case.rs` — `BodyOp::PerimeterChamfer`:**
   ```rust
   /// Continuous 45-degree perimeter chamfer along each shell's outer top or bottom boundary.
   PerimeterChamfer {
       id: String,
       size: f64,
       top: bool,
       /// Optional outward unit normal for selecting a tilted/oblique cap face
       /// (e.g., a sloped underside clipped by `ClipPlane`). When `None`, selects
       /// horizontal `±Z` cap faces (`+Z` if `top`, `-Z` if `!top`).
       #[serde(default, skip_serializing_if = "Option::is_none")]
       target_normal: Option<Vec3>,
       #[serde(default, skip_serializing_if = "Option::is_none")]
       semantic: Option<FeatureSemantic>,
   },
   ```
   - `BodyOp::validate` validates that when `target_normal` is `Some(n)`: all components are finite, `len = (n.x*n.x + n.y*n.y + n.z*n.z).sqrt() > 1e-9`, unit `nz = n.z / len` satisfies `nz > 0.5` when `top` or `nz < -0.5` when `!top`.
   - Backward-compatible serde: omitting `target_normal` deserializes to `None`.
2. **`cad/core/src/lib.rs` — `pub mod fx_hash;`:**
   - Exposes `FxHasher`, `FxHashMap`, `FxHashSet`, `fx_map_with_capacity`, `fx_set_with_capacity` (moved/re-exported from `layered/brep.rs`) so `cad/wasm/src/model/feature_edges.rs` shares one implementation with zero new crates.
3. **`cad/core/src/layered/build.rs` & `preview/ops.rs`:**
   - Remove all keyboard-domain roof/containment checks (`MIN_BLIND_ROOF_MM`, `MIN_MAGNET_BLIND_WALL_MM`, `BodyRole::TopCase`/`BottomCase` directional backing, `FeatureSemantic::MagnetRail`/`MagnetPocket` second stock sweeps). `cad/core` executes geometric operations faithfully and validates purely geometric/topological invariants (finite coordinates, non-degenerate rings, manifoldness, shell connectivity).

---

## 4. Multi-Wave Execution Plan

Track 4 executes in **4 sequential waves (`4A` → `4B` → `4C` → `4D`)**. Every wave runs strictly file-disjoint parallel worktree lanes (via `delegate_task` with `isolation: "worktree"`, `mode: "async"`, spread across providers per `docs/agents/model-routing.md`), followed by coordinator integration, verification, and a mandatory read-only review on Codex Sol (`gpt-6.2-sol`, `reasoningEffort: "high"`, `isolation: "shared"`) before wave closeout.

> **Build-Lock Rule (ALL Waves):** Every Cargo, wasm-pack, `build-web.py`, and `check.py` invocation MUST bind FD 9 explicitly and isolate `TMPDIR`:
> ```bash
> exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9
> export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"
> ```
> Parallel worktree delegates run **only** fast crate-scoped checks (`cargo check -p ...`, `cargo test -p ...`); full `scripts/check.py` and `build-web.py` runs stay serialized on the coordinator's main worktree after merging lanes.

---

### Wave 4A: Foundation Utilities, Evict `modules` & `electronics`, and Deduplicate `cad/core` `brep3d` + `FxHasher`

**Goal:** Sever non-case domains from `mechanical-base` into `boardstudio-core-modules` and `boardstudio-core-electronics`, land shared 2D geometry helpers in `kernel`, and complete pure geometric/hasher deduplication inside `cad/`.

#### Coordinator Prep (Serial on `dev`, commit before fanning out)
1. Move `plate_case_ir` into `core/crates/kernel/src/case.rs` (re-exporting `pub use crate::case::plate_case_ir;` in `core/crates/mechanical-base/src/mechanical/profiles.rs`).
2. Add canonical 2D helpers to `core/crates/kernel/src/geometry2d.rs`:
   - `outer_rings(contours: &[Contour]) -> Vec<Contour>`
   - `as_ccw(points: Vec<Vec2>) -> Vec<Vec2>`
   - `non_zero_union(contours: &[Contour], extras: &[Vec<Vec2>]) -> Vec<Contour>` (preserving the `FillRule::NonZero` + CCW/CW orientation invariant — **never** `FillRule::EvenOdd`!)
   - `non_zero_difference(subject: &[Contour], clip: &[Contour]) -> Vec<Contour>`
   - `overlay_contours(subject: &[Contour], clip: &[Contour], rule: BooleanOverlayRule) -> Result<Vec<Contour>, String>`
   - `clip_half_plane(pts: Vec<(f64, f64)>, bound: f64, keep_ge: bool) -> Vec<(f64, f64)>`
   - `compass_side(normal: Vec2) -> usize`
   - `ring_edge_lengths(ring: &Contour) -> (Vec<f64>, f64)` & `ring_edge_segments(points: &[Vec2]) -> impl Iterator<Item = (Vec2, Vec2)>`
3. Add `body_z_span_or_zero(body: &CaseIR) -> (f64, f64)` to `core/crates/mechanical-base/src/mechanical/datums.rs`.
4. Create empty crate manifests `core/crates/modules/Cargo.toml` (`boardstudio-core-modules`, `edition = "2024"`, `license = "MIT OR Apache-2.0"`, `[lints] workspace = true`) and `core/crates/electronics/Cargo.toml` (`boardstudio-core-electronics`, same headers). Add `boardstudio-core-modules = { opt-level = 2 }` and `boardstudio-core-electronics = { opt-level = 2 }` to `[profile.dev.package]` in root `Cargo.toml` only if needed (or leave default; verify zero Cargo manifest warnings).

#### Parallel Worktree Lanes (100% File-Disjoint)

| Lane | Strictly Owned Paths | Tasks | Lane-Local Verification |
| --- | --- | --- | --- |
| **4A-1** | `core/crates/modules/**`, `core/crates/mechanical-base/src/modules.rs`, `core/crates/mechanical-base/src/modules/**` | Move all 7 `modules` files into `core/crates/modules/src/` with `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]`. Replace `crate::mechanical::profiles::plate_case_ir` in `preview.rs:71,97` & `occupancy.rs:484,520,610` with `boardstudio_core_kernel::case::plate_case_ir`. Replace `test_support::rect_points` in `occupancy.rs:874` with a 4-line local test helper. Delete `mechanical-base/src/modules*`. | `cargo test -p boardstudio-core-modules --locked` |
| **4A-2** | `core/crates/electronics/**`, `core/crates/mechanical-base/src/electrical.rs`, `core/crates/mechanical-base/src/electrical/**`, `core/crates/mechanical-base/src/electrical_peripherals.rs`, `core/crates/mechanical-base/src/keymap.rs` | Move all 8 files into `core/crates/electronics/src/` with `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]`. Point `modules::*` imports at `boardstudio_core_modules::modules`, `inputs`/`hash` at `boardstudio_core_kernel`. Inline the 3 tiny test builders used by `electrical_peripherals.rs:175` (`definition`, `part_full`, `board`). Delete `mechanical-base/src/{electrical*,keymap.rs}`. | `cargo check -p boardstudio-core-electronics --locked` *(full test runs after coordinator merges 4A-1 + 4A-2)* |
| **4A-3** | `cad/core/src/lib.rs`, `cad/core/src/layered/brep.rs`, `cad/core/src/layered/brep3d/{geom.rs,chamfer.rs,cross_bore.rs,sloped_pocket.rs}`, `cad/core/src/layered/preview/chamfer.rs`, `cad/wasm/src/model/feature_edges.rs` | Move/consolidate `z_on_plane`, `parity_inside`, `face_z_range`, `segment_dist_2d`, `polyline_distance`, `segments_cross`, `polylines_distance`, and `Face` hole-insertion helpers into `cad/core/src/layered/brep3d/geom.rs` (`pub(in crate::layered)`). Remove duplicates in `brep3d/chamfer.rs:166`, `preview/chamfer.rs:28,36`, `brep3d/sloped_pocket.rs:161-390`, `brep3d/cross_bore.rs:474,657`. Expose `pub mod fx_hash` from `cad/core/src/lib.rs` (backed by `brep.rs:31-148`) and delete duplicate `FxHasher`/`FxBuildHasher` in `cad/wasm/src/model/feature_edges.rs:14-64`. Surgically run `rustfmt <modified cad files>`. | `(cd cad && cargo test --profile cad-test -p boardstudio-cad -p boardstudio-cad-wasm --locked)` |

#### Coordinator Merge, Rewire & Wave 4A Closeout
1. Merge 4A-1, 4A-2, 4A-3; immediately `git worktree remove` all 3 delegate worktrees.
2. Rewire manifests and imports:
   - `core/crates/mechanical-base/{Cargo.toml,src/lib.rs}`: add `boardstudio-core-modules`, remove `pub mod electrical; pub mod electrical_peripherals; pub mod keymap; pub mod modules;`, import `pub(crate) use boardstudio_core_modules::modules;`.
   - `core/crates/mechanical-compilers/{Cargo.toml,src/lib.rs}`: add `boardstudio-core-modules`, switch `pub(crate) use boardstudio_core_modules::modules;`.
   - `core/crates/artifact/{Cargo.toml,src/lib.rs}`: replace `boardstudio-core-mechanical-base` with `boardstudio-core-modules`.
   - `core/crates/mechanical/src/lib.rs`: remove `electrical`, `electrical_peripherals`, `keymap`, `modules` from `pub use boardstudio_core_mechanical_base::{...}`.
   - `core/crates/engine/{Cargo.toml,src/lib.rs}` & `core/Cargo.toml` & `core/src/lib.rs`: depend on `boardstudio-core-modules` and `boardstudio-core-electronics`; re-export `electrical`, `electrical_peripherals` cleanly.
   - `web/crates/pcb/{Cargo.toml,src/**}`: add `boardstudio-core-electronics`, switch the 7 `electrical` import sites from `boardstudio_core_mechanical_base::electrical` to `boardstudio_core_electronics::electrical`.
   - `web/crates/workspaces/{Cargo.toml,src/**}`: **remove** `boardstudio-core-mechanical-base`, add `boardstudio-core-electronics`, switch `encoder.rs:3` & `setup/controller/wiring.rs:3` to `boardstudio_core_electronics::electrical`, switch `demo_projects/tests.rs:208` to `boardstudio_core::mechanical::rules::is_standard_gasket_support_length`.
   - `web/crates/runtime/{Cargo.toml,src/**}`: add `boardstudio-core-electronics`, switch the 5 `boardstudio_core_mechanical::electrical` sites to `boardstudio_core_electronics::electrical`.
   - Update `scripts/test-check.py` if any crate list assertions reference the moved paths (check `scripts/test-check.py:123`).
3. Verification (under FD 9 lock):
   - `python3 scripts/build-web.py --providers-only`
   - `python3 scripts/check.py quick`
   - `python3 scripts/check.py repo tooling`
   - `python3 cad/scripts/test-cad-browser.py`
   - `cargo check -p boardstudio-web-worker-host --target wasm32-unknown-unknown --features cad --locked`
   - `python3 docs/plans/clean-slate-reduction/check_reduction.py --base <4A_BASE> --head HEAD --advisory-loc --must-delete core/crates/mechanical-base/src/modules --must-delete core/crates/mechanical-base/src/electrical --must-delete core/crates/mechanical-base/src/electrical_peripherals.rs --must-delete core/crates/mechanical-base/src/keymap.rs`
4. Read-only architectural review via Codex Sol (`gpt-6.2-sol`, `reasoningEffort: "high"`, `isolation: "shared"`).

---

### Wave 4B: Evict `gasket/**` into `mechanical-compilers`, Kill `ResolveAuthorAssembly`, & Clean `mechanical-base` Boundaries

**Goal:** Remove all 11.1k LOC of `mechanical/gasket/**` from `mechanical-base`, delete the `ResolveAuthorAssembly` cyclic callback hack, replace inverted `gasket: bool` flags in `ports.rs`, and eliminate throwaway resolver churn in `outline_prep.rs`.

#### Coordinator Prep (Serial before fanning out)
1. Relocate the 3 non-gasket primitives referenced inside `mechanical-base`:
   - `INTERNAL_GASKET_TRAVEL` (`0.2`) → `core/crates/mechanical-base/src/mechanical/rules.rs` (update `datums.rs:65,287` & `stack.rs:172`).
   - `is_gasket_tab_definition` → `core/crates/mechanical-base/src/mechanical/profiles.rs` (update `outline_prep.rs:78`).
   - `case_finding` → `core/crates/mechanical-base/src/mechanical/types.rs` (update `ports.rs:300,750,762,777` & `compilers/top_windows.rs:20`).
2. Extend `core/crates/mechanical-base/src/mechanical/joints.rs`:
   - Add `pub seat_lead: Option<(f64, f64)>`, `pub insert_length: Option<f64>`, and `pub hardware_notes: Option<String>` (default `None`) to `JointHardwareSpec`.
   - Support `ScrewHeadProfile::Countersunk` emitting `CaseFeature::ConicalSeat` (preserving `FeatureSemantic::Countersink`) and optional `seat_lead` emitting `CaseFeature::ConicalSeat` (preserving `FeatureSemantic::HeatSetInsertLead` / `TappedHole`) in `compile_joints`.
   - Expose `pub fn receiver_hardware(config, body_id, hole_diameter, pass_thickness, seat_depth) -> (FeatureSemantic, JointHardwareSpec)` as the single source of truth for receiver insert/tap selection.

#### Parallel Worktree Lanes (100% File-Disjoint)

| Lane | Strictly Owned Paths | Tasks | Lane-Local Verification |
| --- | --- | --- | --- |
| **4B-1** | `core/crates/mechanical-base/src/mechanical/{gasket.rs,gasket/**,inputs.rs,inputs/**}`, `core/crates/mechanical-compilers/src/{gasket.rs,gasket/**,inputs.rs,lib.rs}` | Move all 17 `gasket` files into `core/crates/mechanical-compilers/src/gasket/`. Move pair-linked resolution (`effective_inputs`, `effective_inputs_inner`, `resolved_pair_gasket_features`, `resolved_pair_gasket_supports`, `resolved_pair_magnetic_rails`, `author_resolved_assembly`, `author_resolved_gasket_assembly`, `ResolvedPairGasketFeatures`, `SuppressedPairMagneticRail`, `AUTHOR_GASKET_RESOLVES`) into `mechanical-compilers/src/inputs.rs`, calling `crate::resolve::resolve` and `crate::gasket::shared::on_tracks` directly. **Delete `ResolveAuthorAssembly` and all `*_with` callback shims.** Fix the dead `\|\| !part_id.is_empty()` tautology at `gasket/shared.rs:730` (enforce `canonical.starts_with("gasket-tab/") \|\| canonical != part_id` and add unit test verifying non-tab IDs return `false`). Convert `validate_gasket_motion` (`gasket/internal/motion/validation.rs:1032-1056`) from `impl MechanicalResolver` to a free function `validate_motion(...)`. Delete `mechanical-base/src/mechanical/gasket*`. | `cargo test -p boardstudio-core-mechanical-base -p boardstudio-core-mechanical-compilers --locked --lib` |
| **4B-2** | `core/crates/mechanical-base/src/mechanical/{ports.rs,ports/tests.rs,outline_prep.rs,resolver.rs,placement.rs,mechanical_checks.rs}`, `core/crates/mechanical-base/src/mechanical.rs` | Replace `gasket: bool` in `ports::fit_openings` and `ports::apply_extra_ports` with `pub struct PortFittingPolicy { pub refit_extended_walls: bool, pub split_board_ports_across_seam: bool }` (with `Default` = `refit_extended_walls: false, split_board_ports_across_seam: true`); make `apply_extra_ports` unconditionally handle multi-body attachment port splitting (removing the inverted `if gasket` branch at `ports.rs:838`!). Split `outline_prep::build_keepouts` into `build_base_keepouts` (frame-independent) + `apply_frame_ports` (frame-dependent) and refactor `pcb_tab_obstacles` (`outline_prep.rs:281-313`) onto a lightweight finding sink with **zero throwaway `MechanicalResolver` / `empty_assembly`**. Replace `joints.rs::receiver_stock` with `datums::body_z_span_or_zero`. Switch `placement.rs:3` and `mechanical_checks.rs:406` to `kernel::geometry2d::{ring_edge_lengths, ring_edge_segments}`. Update `mechanical-base/src/mechanical.rs` to drop `pub mod gasket;` and `magnetic_rail_disc_centers`. | `cargo test -p boardstudio-core-mechanical-base --locked --lib` |

#### Coordinator Merge & Wave 4B Closeout
1. Merge 4B-1 and 4B-2; immediately `git worktree remove` both delegate worktrees.
2. Update the 3 bridge call sites in `mechanical-compilers` (`construction.rs:32` → call `crate::gasket::internal::motion::validation::validate_motion`, `resolve.rs:478,486` → pass `PortFittingPolicy`, `compilers/gasket.rs:51` → drop `resolve_author` field from `GasketInputs`) and re-export `gasket` & `magnetic_rail_disc_centers` from `mechanical-compilers::mechanical` and `mechanical::mechanical` so `web/crates/case` and `live_interference` compile cleanly.
3. Verification (under FD 9 lock):
   - `python3 scripts/check.py quick`
   - `python3 scripts/check.py repo tooling`
   - `python3 docs/plans/clean-slate-reduction/check_reduction.py --base <4B_BASE> --head HEAD --advisory-loc --must-delete core/crates/mechanical-base/src/mechanical/gasket --must-delete core/crates/mechanical-base/src/mechanical/gasket.rs --forbid-symbol ResolveAuthorAssembly --forbid-symbol resolved_pair_gasket_features_with`
4. Read-only architectural review via Codex Sol (`gpt-6.2-sol`, `reasoningEffort: "high"`, `isolation: "shared"`).

---

### Wave 4C: Architecture Compiler Isolation, Gasket Internal Unification & 2D Helper Sweep

**Goal:** Eliminate the remaining gasket leaks across `resolve.rs`/`stages.rs`/`construction.rs`/`CompiledEnclosure`, unify gasket closure screws onto `JointSpec`, consolidate `BlockerSpec` / alignment-lip / `receiver_hardware` / `SupportFitFailure`+`RailFitFailure` duplicates, clean up `BezelProbe`, and finish the 2D geometry helper sweep.

#### Coordinator Prep (Serial before fanning out)
1. Define the clean cross-lane contract in `core/crates/mechanical-compilers/src/compilers/shared.rs`:
   - `pub struct GasketCompiledOutputs { pub supports: Vec<MechanicalGasketSupport>, pub tracks: Vec<MechanicalGasketTrack>, pub closure_sites: Vec<MechanicalClosureSite>, pub magnetic_rails: Vec<ResolvedMagneticRail> }`
   - `pub struct GasketCompileSink` (or `&mut CompiledEnclosure` directly) accepted by `gasket::generate(...)` so `gasket/internal/*` writes bodies/stack/diagnostics/joints/hardware/materials/gasket_outputs directly without any `MechanicalAssembly` staging struct!
   - Update `mechanical_checks::apply_allowance` to accept `(config, plate_contours: &mut Vec<Contour>, nominal_plate_contours: &mut Vec<Contour>, bodies: &mut [CaseIR], diagnostics: &mut Vec<Finding>, generation_blocked: &mut bool)` (eliminating its dependency on `MechanicalAssembly`).
   - Add `ArchitectureCompiler` hook methods (with sensible non-gasket defaults):
     - `fn port_policy(&self) -> PortFittingPolicy { PortFittingPolicy::default() }`
     - `fn post_prepare_validate(&self, _doc: &ProjectDoc, _config: &MechanicalConfiguration, _components: &[(String, CaseOpening)], _prepared: &PreparedCaseAssemblyIR, _result: &mut MechanicalAssembly) {}`

#### Parallel Worktree Lanes (100% File-Disjoint)

| Lane | Strictly Owned Paths | Tasks | Lane-Local Verification |
| --- | --- | --- | --- |
| **4C-1** | `core/crates/mechanical-compilers/src/{resolve.rs,stages.rs,construction.rs,compilers.rs,compilers/shared.rs,compilers/gasket.rs,compilers/mounts.rs,compilers/two_piece.rs,compilers/top_windows.rs}` | 1. Replace 4 bare gasket fields on `CompiledEnclosure` with `pub gasket_outputs: Option<GasketCompiledOutputs>`. Delete the `empty_assembly` / `mem::take` / destructuring shuffle in `compilers/gasket.rs:30-146` and the dummy `""`-receiver joint loop in `compilers/gasket.rs:77-92` (now emitted as real `JointSpec` entries by Lane 4C-2!).<br>2. Wire `compiler.port_policy()` into `resolve.rs:478-493` (passing `ctx.auto_openings` to `fit_openings` and `extra_ports` to `apply_extra_ports` separately — removing `all_auto_ports` and `gasket: bool`!) and `compiler.post_prepare_validate(...)` into `construction.rs:32` (removing unconditional `validate_gasket_motion`).<br>3. Clean up `resolve.rs` `early_gbo` and `prior_blocked` while **strictly preserving `frame-outline` diagnostic order before `validate_base_inputs`** whenever `gasket_board_outline` does not supply replacement contours.<br>4. Clean up `BezelProbe` (`stages.rs:43-135`): delete unreachable `is_monolithic_tray` branch at line 100, reuse `build_base_keepouts` instead of instantiating a throwaway `MechanicalResolver` + full `build_keepouts` pass.<br>5. Extract unified `blocker_windows` (from `two_piece.rs:169-286`) and unified alignment-lip validation/staging (from `two_piece.rs:1153-1404` & `compilers/gasket.rs:161-388`) into `compilers/shared.rs`.<br>6. Delete duplicate `receiver_hardware` (`compilers/mounts.rs:61-99`) and call `joints::receiver_hardware`.<br>7. Delete duplicate `outer_rings` (`two_piece.rs:45`), `as_ccw` (`top_windows.rs:579`), `profile_overlay`/`difference`/`intersection` (`shared.rs:868-883`), and inline `body_z_span` (`construction.rs:119-125`), switching all call sites to `kernel::geometry2d` & `datums::body_z_span_or_zero`. | `cargo test -p boardstudio-core-mechanical-compilers --locked --lib` |
| **4C-2** | `core/crates/mechanical-compilers/src/gasket/**` | 1. Refactor `gasket::internal::styles.rs:10-145`: keep only gasket-specific rectangular `SupportPrism` (`land:{id}`, `closure-boss:{id}`) and boss clearance `CaseOpening`; emit real `JointSpec` entries (`JointKind::ClosureScrew`, `receiver_body_id: "top-case"`, `pass_through_body_ids: vec!["bottom"]`, `z_from: env.bottom_z`, `z_to: env.parting - env.boss_depth`, explicit `JointHardwareSpec` with `seat_lead`, `insert_length`, `hardware_notes`, `needs_pcb_hole`) so `joints::compile_joints` generates bores, counterbores/countersinks, insert/tap seats + leads, BOM specs, and PCB drill requirements uniformly.<br>2. Switch `gasket/internal.rs:225-248` to call `compilers::shared::blocker_windows` (deleting inline `BlockerSpec` duplication).<br>3. Extract a shared `gasket/internal/perimeter_fit.rs` helper unifying the overlapping `SupportFitFailure` (`planning.rs:132-164`) & `RailFitFailure` (`magnetic_rails.rs:24-61`) causes/formatting and duplicated region-lookup / fallback-anchor / outline-key staleness loops (`planning.rs:860-965` vs `magnetic_rails.rs:415-560`).<br>4. Delete duplicate `union` (`gasket/shared.rs:57`), `ring_edges` (`748`), `outer_rings` (`774`), `compass_side` (`788`), and `clip_half_plane` (`1281`), delegating to `kernel::geometry2d`. | `cargo test -p boardstudio-core-mechanical-compilers --locked --lib` *(after coordinator merges 4C-1 + 4C-2)* |
| **4C-3** | `core/crates/mechanical/src/mechanical/tests/cross_section.rs`, `core/crates/mechanical-base/src/mechanical/dfm.rs` *(inline `wall_height` cleanup only)* | Replace duplicate `body_z_span` at `tests/cross_section.rs:14-21` and inline `wall_height` calculation at `dfm.rs:814-818` with `datums::body_z_span_or_zero`. Replace any remaining inline `.iter().filter(\|c\| !c.hole)` in `mechanical-base` (`foam.rs`, `resolver.rs`, `exact_lowering.rs`) with `geometry2d::outer_rings`. | `cargo test -p boardstudio-core-mechanical --locked --lib` |

#### Coordinator Merge & Wave 4C Closeout
1. Merge 4C-1, 4C-2, 4C-3; immediately `git worktree remove` all 3 delegate worktrees.
2. Verify feature-ID and BOM parity for gasket closure screws (check `core/crates/mechanical/src/mechanical/tests/gasket_tests.rs`, `dfm_tests.rs`, and `web/crates/workspaces/src/demo_projects/tests.rs` — adjust `JointSpec` ID formatting only if an existing snapshot expects `"bore:{id}"` / `"head:{id}"` / `"screw:{id}"`, or confirm exact test expectations without silently relaxing assertions!).
3. Verification (under FD 9 lock):
   - `python3 scripts/check.py quick`
   - `python3 scripts/check.py repo tooling`
   - `python3 docs/plans/clean-slate-reduction/check_reduction.py --base <4C_BASE> --head HEAD --advisory-loc --max-relocation-ratio 0.25 --max-pattern 'core/crates/mechanical-compilers/src/compilers/gasket.rs:empty_assembly=0' --max-pattern 'core/crates/mechanical-base/src/mechanical/ports.rs:gasket:\s*bool=0' --max-pattern 'core/crates/mechanical-compilers/src/stages.rs:is_monolithic_tray=1'`
4. Read-only architectural review via Codex Sol (`gpt-6.2-sol`, `reasoningEffort: "high"`, `isolation: "shared"`).

---

### Wave 4D: Evict Keyboard Domain Rules from `cad/core` (`dfm.rs` Blind Checks & Explicit `PerimeterChamfer::target_normal`)

**Goal:** Move blind magnet-pocket & blind receiver roof/containment checks upstream to `core/crates/mechanical-base/src/mechanical/dfm.rs`, delete both redundant 2D stock sweeps in `cad/core`, and replace the typing-wedge chamfer heuristic in `brep3d/chamfer.rs` and `preview/chamfer.rs` with explicit `BodyOp::PerimeterChamfer::target_normal`.

#### Coordinator Prep (Serial before fanning out)
1. Update `BodyOp::PerimeterChamfer` in `contracts/rust/src/case.rs:385-391` to add:
   ```rust
   #[serde(default, skip_serializing_if = "Option::is_none")]
   target_normal: Option<Vec3>,
   ```
   and add finite/non-zero/sign validation for `target_normal` in `BodyOp::validate` (`contracts/rust/src/case.rs:597`).
2. Confirm `cargo check -p boardstudio-contracts --locked` passes.

#### Parallel Worktree Lanes (100% File-Disjoint)

| Lane | Strictly Owned Paths | Tasks | Lane-Local Verification |
| --- | --- | --- | --- |
| **4D-1** | `core/crates/mechanical-base/src/mechanical/dfm.rs`, `core/crates/mechanical-compilers/src/compilers/sculpting/{chamfers.rs,tests.rs}`, `core/crates/mechanical/src/mechanical/tests/dfm_tests.rs`, `web/crates/workspaces/src/demo_projects/tests.rs` | 1. Add authoritative blind-receiver & blind-magnet-pocket DFM validation to `dfm.rs` (`check_blind_ops_and_seats` called in `check_with_fixes`):<br>   - Enforce `MIN_BLIND_ROOF_MM = 1.5` for `FeatureSemantic::{HeatSetInsert, HeatSetInsertLead, TappedHole}` and `MIN_MAGNET_BLIND_WALL_MM = 1.0` for `FeatureSemantic::{MagnetRail, MagnetPocket}`.<br>   - Enforce directional backing by `BodyRole` (`BottomCase` requires solid floor below pocket; `TopCase` requires solid roof above pocket; other roles require either).<br>   - For `BodyOp`-lowered bodies, validate both backing thickness and XY/Z stock containment across the pocket's exact footprint against the body's positive `Extrude`/`UnionPrism`/`UnionCylinder` stock ops (including disjoint multi-region bodies where a pocket sits in a shorter region!). Emit `Severity::Error` (`mechanical:dfm:blind-roof:...` / `mechanical:dfm:blind-containment:...`) so `generation_blocked` catches violations *before* CAD export.<br>2. Port all blind-roof & magnet-containment domain tests from `cad/core/src/layered/tests.rs:1855-1897,2180-2288` & `layered_preview.rs:403-866` into `core/crates/mechanical/src/mechanical/tests/dfm_tests.rs`.<br>3. Update `compilers/sculpting/chamfers.rs:123`: when `!top`, check if the shell carries a tilted underside `ClipPlane` (or compute `SlopedUnderside::from_tilt_angles` outward unit normal) and populate `target_normal: Some(normal)`; otherwise `target_normal: None`. Update `sculpting/tests.rs` & `demo_projects/tests.rs:1628,1640` to assert `target_normal` is `Some` on wedged boards and `None` on flat boards. | `cargo test -p boardstudio-core-mechanical-base -p boardstudio-core-mechanical-compilers -p boardstudio-core-mechanical --locked` |
| **4D-2** | `cad/core/src/layered/{build.rs,preview/ops.rs,brep3d.rs,brep3d/chamfer.rs,preview.rs,preview/chamfer.rs,tests.rs,tests/layered_preview.rs}`, `cad/core/src/{export_tests.rs,test_support.rs}` | 1. Delete `MIN_BLIND_ROOF_MM`, `MIN_MAGNET_BLIND_WALL_MM`, `is_blind_receiver_semantic`, `min_blind_roof_for_semantic`, `validate_blind_pocket_containment`, `blind_magnet_op_roof`, `bands_cover_profile_span`, and `validate_blind_ops_stock` from `cad/core/src/layered/build.rs:18-173,1158` (if legacy `CaseFeature` still exists prior to Track 1, keep purely geometric `blind_seats` drill-span clipping without domain roof-thickness constants or `BodyRole` branching).<br>2. Delete `preview_bands_cover_span` and `validate_blind_ops_preview` from `cad/core/src/layered/preview/ops.rs:4,514-610`.<br>3. Replace the typing-wedge heuristic in `cad/core/src/layered/brep3d/chamfer.rs:78-97` and `cad/core/src/layered/preview/chamfer.rs:84-94` with explicit `target_normal: Option<Vector3>` selection: when `Some(dir)`, normalize `dir` and select planar caps with `n.dot(dir) > 1.0 - 1e-4` touching `shell_min_z` (`dir.z < 0`) or `shell_max_z` (`dir.z > 0`); when `None`, select horizontal `±Z` caps only.<br>4. Update `cad/core/src/{export_tests.rs,test_support.rs}` sloped-wedge chamfer test fixtures to pass explicit `target_normal: Some(...)`. Remove migrated domain-policy rejection assertions from `cad/core/src/layered/tests.rs` & `layered_preview.rs` while **keeping all geometric, volume, manifold, NaN-rejection, and STEP/STL golden tests intact**.<br>5. Surgically run `rustfmt <modified cad files>`. | `(cd cad && cargo test --profile cad-test -p boardstudio-cad -p boardstudio-cad-wasm --locked)` |

#### Coordinator Merge & Final Track 4 Verification Gate
1. Merge 4D-1 and 4D-2; immediately `git worktree remove` both delegate worktrees.
2. Run the full verification matrix under FD 9 lock (logging long outputs to `.evidence/track4-*.log`):
   - `python3 scripts/build-web.py --providers-only`
   - `cargo check -p boardstudio-web-worker-host --target wasm32-unknown-unknown --features cad --locked`
   - `python3 cad/scripts/test-cad-browser.py`
   - `python3 scripts/check.py repo tooling`
   - `python3 scripts/check.py deny`
   - `python3 scripts/check.py` (full gate including native, lint, wasm, browser)
   - `python3 docs/plans/clean-slate-reduction/check_reduction.py` (final cumulative gate below)
3. Run final read-only architectural review via Codex Sol (`gpt-6.2-sol`, `reasoningEffort: "high"`, `isolation: "shared"`) and record clean wave closeout.

---

## 5. Structural Hard Gates (`check_reduction.py`) & Test Matrix

### 5.1 Cumulative `check_reduction.py` Hard Gate (Run Against Track 4 Base Commit)

Note: Pure crate-move waves (`4A`, `4B`) relocate code into new crates and should NOT set `--max-relocation-ratio` on moved directories; deduplication/deletion waves (`4C`, `4D`) and the cumulative gate enforce strict anti-bloat (`--advisory-loc`, hard `<= 0` net Prod Rust LOC floor) plus structural hard gates:

```bash
python3 docs/plans/clean-slate-reduction/check_reduction.py \
  --base c52789b3c \
  --head HEAD \
  --advisory-loc \
  --max-prod-delta 0 \
  --max-test-delta 200 \
  --must-delete core/crates/mechanical-base/src/modules \
  --must-delete core/crates/mechanical-base/src/modules.rs \
  --must-delete core/crates/mechanical-base/src/electrical \
  --must-delete core/crates/mechanical-base/src/electrical.rs \
  --must-delete core/crates/mechanical-base/src/electrical_peripherals.rs \
  --must-delete core/crates/mechanical-base/src/keymap.rs \
  --must-delete core/crates/mechanical-base/src/mechanical/gasket \
  --must-delete core/crates/mechanical-base/src/mechanical/gasket.rs \
  --forbid-symbol ResolveAuthorAssembly \
  --forbid-symbol resolved_pair_gasket_features_with \
  --forbid-symbol validate_blind_ops_stock \
  --forbid-symbol validate_blind_ops_preview \
  --forbid-symbol blind_magnet_op_roof \
  --forbid-symbol FxBuildHasher \
  --max-pattern 'cad/core/src/layered:MIN_BLIND_ROOF_MM|MIN_MAGNET_BLIND_WALL_MM=0' \
  --max-pattern 'cad/core/src/layered:BodyRole::(TopCase|BottomCase)=0' \
  --max-pattern 'cad/core/src/layered:FeatureSemantic::(MagnetRail|MagnetPocket)=0' \
  --max-pattern 'cad/core/src/layered/brep3d/chamfer.rs:n\.x\.hypot\(n\.y\)=0' \
  --max-pattern 'cad/core/src/layered/preview/chamfer.rs:n\.x\.hypot\(n\.y\)=0' \
  --max-pattern 'cad/core/src/layered:fn (parity_inside|z_on_plane|face_z_range|orthonormal_frame)\b=4' \
  --max-pattern 'cad/wasm/src/model/feature_edges.rs:struct FxHasher=0' \
  --max-pattern 'core/crates/mechanical-base/src/mechanical/ports.rs:gasket:\s*bool=0' \
  --max-pattern 'core/crates/mechanical-compilers/src/compilers/gasket.rs:empty_assembly=0' \
  --max-pattern 'core/crates/mechanical-compilers/src/compilers/mounts.rs:fn receiver_hardware=0' \
  --max-pattern 'core/crates/mechanical-compilers/src/compilers/two_piece.rs:fn outer_rings=0' \
  --max-pattern 'core/crates/mechanical-compilers/src/compilers/top_windows.rs:fn as_ccw=0' \
  --max-pattern 'core/crates/mechanical-compilers/src/stages.rs:is_monolithic_tray=1' \
  --max-file-lines core/crates/mechanical-compilers/src/gasket/internal/styles.rs=160 \
  --max-file-lines core/crates/mechanical-compilers/src/compilers/gasket.rs=240
```

*Notes on gate tuning:*
- `LAYER-DIRECTION` runs automatically inside `check_reduction.py` on every invocation.
- `--max-pattern 'cad/core/src/layered:fn (parity_inside|z_on_plane|face_z_range|orthonormal_frame)\b=4'` guarantees exactly one definition of each helper in `brep3d/geom.rs` (4 total across all of `cad/core/src/layered`).
- `--max-test-delta 200` allows cleanly porting migrated blind-roof DFM tests without stripping test assertions; adjust to `0` if net test LOC decreases as expected when `cad/core` domain tests move cleanly to `dfm_tests.rs`.
- Advisory (non-gating) expected net Prod Rust LOC reduction across Track 4: **-800 to -1,400 prod code lines** (from deleting bespoke hardware/blocker/lip/fit-failure/2D-helper/brep3d/FxHasher/blind-sweep duplicates, while relocating ~14.1k prod LOC cleanly across crate boundaries).

### 5.2 Complete Verification & Test Matrix

| Gate | Exact Command (inside FD 9 lock) | Required Waves |
| --- | --- | --- |
| Fast workspace check + clippy + targeted tests | `python3 scripts/check.py quick` | 4A, 4B, 4C, 4D |
| Cross-script repo & tooling integrity | `python3 scripts/check.py repo tooling` | 4A, 4B, 4C, 4D |
| Native CAD workspace + STEP/STL export tests | `(cd cad && cargo test --profile cad-test --workspace --locked)` | 4A, 4D |
| Rebuild CAD WASM provider (`cad/wasm/pkg`) | `python3 scripts/build-web.py --providers-only` | 4A, 4D |
| Real Chrome CAD WASM browser tests | `python3 cad/scripts/test-cad-browser.py` | 4A, 4D |
| WASM `cad_worker` feature gate (never covered by native tests!) | `cargo check -p boardstudio-web-worker-host --target wasm32-unknown-unknown --features cad --locked` | 4A, 4D |
| Mechanical worker WASM build + verify `electronics` absent from `cargo tree` | `cargo tree -p boardstudio-mechanical-worker --target wasm32-unknown-unknown \| rg 'boardstudio-core-electronics'` *(must exit 1 / zero matches)* | 4A, 4D |
| License & dependency policy (`deny.toml` + `cad/deny.toml`) | `python3 scripts/check.py deny` | 4A, 4D |
| Zero Cargo manifest warnings | `cargo metadata --locked --offline --format-version 1 >/dev/null` *(both root & `cad/`, zero stderr warnings)* | 4A, 4B, 4C, 4D |
| Full release-grade CI gate | `python3 scripts/check.py` | 4D (final) |
| Surgical `cad/` formatting check | `rustfmt --check <modified cad/*.rs files>` | 4A, 4D |

---

## 6. Non-Negotiable Invariants, Risks & Mitigations

1. **Zero Cargo manifest warnings & `deny.toml` compliance:**
   - New crates `core/crates/modules/Cargo.toml` and `core/crates/electronics/Cargo.toml` MUST set `edition = "2024"`, `publish = false`, `license = "MIT OR Apache-2.0"`, `[lints] workspace = true`, and MUST NOT declare `[workspace]` or `resolver`.
   - Zero new external crates are introduced in Track 4 (`FxHasher` is reused from `cad/core`, not added as a dependency), preserving `deny.toml` and `cad/deny.toml` cleanly.
2. **Permanent safety lints:**
   - Both new crates (`core/crates/modules/src/lib.rs`, `core/crates/electronics/src/lib.rs`) MUST open with `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]`.
3. **Surgical `rustfmt` on `cad/`:**
   - Never run `cd cad && cargo fmt --all` (which can touch unrelated files outside the root workspace check). Always format modified `cad/` files surgically with `rustfmt <files>`.
4. **`worker-host` `cad_worker` feature gate:**
   - Native `cargo test`/`clippy` never compiles `cad_worker`; explicitly run `cargo check -p boardstudio-web-worker-host --target wasm32-unknown-unknown --features cad --locked` after `contracts/rust` or `cad/` edits.
5. **Diagnostic ordering invariant (`frame-outline` before `validate_base_inputs`):**
   - In `core/crates/mechanical-compilers/src/resolve.rs:176-183`, whenever `gasket_board_outline` does not supply replacement contours, `resolve_frame_contours` MUST continue running before `validate_base_inputs` so `frame-outline` findings precede base-input findings.
6. **`FillRule::NonZero` vs `FillRule::EvenOdd` polygon safety:**
   - When unifying `non_zero_union` / `non_zero_difference` into `core/crates/kernel/src/geometry2d.rs`, preserve CCW outer / CW hole orientation and `FillRule::NonZero` semantics. **Never** batch overlapping polygons into a single `FillRule::EvenOdd` `geometry::overlay` call (overlapping pads/tabs would invert into holes!).
7. **Risk — Gasket closure screw feature IDs & BOM snapshot parity (Wave 4C):**
   - *Risk:* `gasket/internal/styles.rs:29-143` currently names features `bore:{id}`, `head:{id}`, `{tap|insert}:{id}`, `{tap|insert}-lead:{id}` and BOM items `screw:{id}` / `insert:{id}` with `"Custom screw"` / `"Custom insert"`, whereas `joints::compile_joints` names seats `seat:{id}` and BOM items `joint:{id}`. Downstream tests (`gasket_tests.rs`, `dfm_tests.rs`, `demo_projects/tests.rs`) or DFM checks (`dfm.rs:512-564`) may assert specific feature semantics or hardware specifications.
   - *Mitigation:* Audit every test asserting gasket closure feature IDs or `generated_hardware` before modifying `styles.rs`. Preserve `FeatureSemantic` tags identically (`Counterbore`/`Countersink`, `HeatSetInsert`/`HeatSetInsertLead`/`TappedHole`) and support an explicit `JointHardwareSpec` override for custom gasket hardware/insert BOM emission so neither DFM nor STEP/STL geometry changes by a single micron.
8. **Risk — `gasket/shared.rs:730` tautology fix exposing latent callers (Wave 4B):**
   - *Risk:* Because `|| !part_id.is_empty()` made `is_gasket_tab_id` (or its containing predicate) always return `true` for any `a:b` string, some test or caller might accidentally rely on a non-`gasket-tab/` part ID passing that predicate.
   - *Mitigation:* Run the full `boardstudio-core-mechanical` and `web/crates/case` test suites immediately after removing `|| !part_id.is_empty()` and inspect any failing caller before committing; fix the caller if it was passing a malformed ID rather than restoring the tautology.
9. **Risk — `cad/core` blind-pocket migration vs. Track 1 timing (Wave 4D):**
   - *Risk:* Direct callers of `boardstudio_cad::build_case` in `cad/core` tests previously relied on `cad/core` rejecting <1.0 mm magnet floors or <1.5 mm blind insert roofs. Additionally, if Wave `4D` runs before Track 1 removes legacy `CaseFeature` from `cad/core`, removing `blind_seats` drill clipping would cause legacy blind mount drills to punch through exterior faces.
   - *Mitigation:* Keep all production blind-roof/floor enforcement in `core/crates/mechanical-base/src/mechanical/dfm.rs` (which runs in Stage 4 *before* CAD export and blocks generation on errors). If legacy `CaseFeature` still exists in `cad/core/src/layered/build.rs` when Wave `4D` executes, retain purely geometric `blind_seats` drill clipping while deleting all `MIN_BLIND_ROOF_MM`/`MIN_MAGNET_BLIND_WALL_MM`/`BodyRole` roof checks and both `validate_blind_ops_*` sweeps.
10. **Risk — Exact STEP/STL golden parity on sloped-underside chamfers (Wave 4D):**
    - *Risk:* Changing `select_target_caps` (`brep3d/chamfer.rs:78-97`) and `select_target_plane` (`preview/chamfer.rs:84-94`) to require `target_normal: Some(...)` could silently skip chamfering a wedged underside if any compiler path emits a `ClipPlane` without passing `target_normal` to `BodyOp::PerimeterChamfer`.
    - *Mitigation:* In `compilers/sculpting/chamfers.rs`, derive `target_normal` directly from the shell's existing downward-facing `BodyOp::ClipPlane` normal (not by re-reading config flags separately!), guaranteeing 100% consistency between the clipped plane and the chamfered cap face across all architectures (tray, two-piece, gasket, compound tenting). Verify exact STEP/STL golden tests in `cad/core/src/export_tests.rs` and `web/crates/workspaces/src/demo_projects/tests.rs`.

---

## 7. Closeout Summary & Verified Outcomes (`1e3125e00..1d5b06023`)

| Wave | Merged Commits | Key Delivered Outcomes | Read-Only Review |
| --- | --- | --- | --- |
| **4A** | `43cd2e20c`..`1242dab78` | Extracted `boardstudio-core-modules` (8 files, 3,725 prod LOC) and `boardstudio-core-electronics` (9 files, 1,717 prod LOC, completely off `boardstudio-mechanical-worker`'s wasm32 compile graph); moved `plate_case_ir` to `kernel::case`; added canonical 2D helpers to `kernel::geometry2d`; added `body_z_span_or_zero`; consolidated `cad/core/src/layered/brep3d/geom.rs` and `cad/core/src/fx_hash.rs` (deleting duplicate `FxHasher` in `cad/wasm`). | Crux Alpha: **Approve** |
| **4B** | `82f557b88`..`c0f4f04d4` | Evicted all 17 `gasket/**` files & pair-linked `inputs` to `mechanical-compilers`; deleted `ResolveAuthorAssembly` and all `*_with` shims; fixed `is_pcb_tab_support_id` dead tautology; converted `validate_gasket_motion` to free function `validate_motion`; split `build_base_keepouts` + `apply_frame_ports` and eliminated throwaway `MechanicalResolver` from `pcb_tab_obstacles`; extended `joints.rs` with `receiver_hardware`, `seat_lead`, `insert_length`, `hardware_notes`. | Crux Alpha: **Approve** |
| **4C** | `07821bb00`..`ae2cb2014` | Refactored `gasket::generate` directly onto `&mut CompiledEnclosure` (`compilers/gasket.rs` 154 prod LOC, zero `empty_assembly`); unified `gasket/internal/styles.rs` (151 prod LOC) onto `JointSpec` (`JointKind::ClosureScrew`); added `ArchitectureCompiler::post_prepare_validate`; moved `blocker_windows`/`erode_windows` to `compilers/shared.rs`; cleaned `BezelProbe` onto `BaseKeepouts` (deleting unreachable `is_monolithic_tray`); extracted `gasket/internal/perimeter_fit.rs`; completed `receiver_hardware` / `body_z_span_or_zero` / 2D helper sweep; updated `adoption-reachability.json` & `mechanical-matrix.prepared.json` (bit-identical geometry). | Crux Alpha: **Approve** |
| **4D + Closeout** | `37310ede5`..`1d5b06023` | Added explicit `target_normal: Option<Vec3>` to `BodyOp::PerimeterChamfer` (contract, compiler, CAD); added authoritative blind-pocket/receiver DFM in `dfm.rs` (including custom gasket `hardware.roof` and trailing `ClipPlane` checks); deleted all blind-magnet rules & typing-wedge chamfer heuristics from `cad/core/src/layered/**`; eliminated throwaway `MechanicalResolver` from `preview_automatic_battery`; consolidated `ConicFrame` + `ring_signed_area2_plane` in `cad/core/src/layered/brep.rs`, `BodyOp::id_mut()` in `ShellBuilder::push_op`, and `filleted_exact_rings`/`has_arcs` in `kernel::case`; fixed exposed-weight through-bore across both walled and sheet bottoms. | Opus 5.5 (`high`): H1/M1/M2 & L1/L2/L4/L5/L7 all fixed + 3 regression tests (`1d5b06023`) |

### Verified Post-Track-4 Crate Sizes (`1d5b06023`)

| Crate | Files | Raw LOC | Prod Code LOC | Test Code LOC |
| --- | ---: | ---: | ---: | ---: |
| `boardstudio-core-modules` | 8 | 4,105 | 3,725 | 229 |
| `boardstudio-core-electronics` | 9 | 2,124 | 1,717 | 320 |
| `boardstudio-core-mechanical-base` | 32 | 21,317 | 13,339 *(−50.6% vs `c52789b3c`)* | 5,792 |
| `boardstudio-core-mechanical-compilers` | 49 | 25,901 | 16,618 | 7,158 |
| `boardstudio-core-mechanical` | 49 | 32,842 | 9,667 | 20,707 |
| `cad/core/src/layered` | 28 | 14,834 | 9,115 *(−27.9% vs `c52789b3c`)* | 4,668 |
| `cad/wasm/src` | 22 | 8,200 | 3,616 | 3,939 |

### Final Verification Matrix (`1d5b06023`)
- **Reduction Gate (`1e3125e00..1d5b06023`):** `REDUCTION GATE PASSED` — Production Rust `-1` (`<= 0`), 6% same-dir relocation ratio, all 8 `--must-delete`, all 5 `--forbid-symbol`, all 11 `--max-pattern`, both `--max-file-lines`, `LAYER-DIRECTION`, and `--check-formatted` green.
- **Formatting & Manifests:** `cargo fmt --all --check`, surgical `rustfmt --check` on all modified `cad/**/*.rs`, `cargo metadata --locked --offline` (zero warnings), `cargo tree -p boardstudio-mechanical-worker --target wasm32-unknown-unknown` (`boardstudio-core-electronics` absent).
- **WASM & CAD:** `python3 scripts/build-web.py --providers-only`, `cargo check -p boardstudio-web-worker-host --target wasm32-unknown-unknown --features cad --locked`, `python3 cad/scripts/test-cad-browser.py`, and 429 `cad/` native tests all passed.
- **Full Release Gate (`python3 scripts/check.py --with-case-live`):** `exit_code: 0` (210.8s; 2,949 native tests across 40 binaries, `deny`, `repo`, `tooling`, `lint`, `build`, 51 WASM browser tests, `case-live`, and `case-placement` all green; log in `.evidence/track4-final.log`).

---

## 8. Historical Handoff Checklist & Kickoff Prompt (Completed)

### Pre-Execution Checklist
- [ ] Confirm base branch `dev` is clean and rebased onto completed Track 1 / Track 2 commits (or confirm Wave `4A` is starting independently on `c52789b3c`).
- [ ] Check disk space (`df -h .` > 50 GiB free) and prune any stale delegate worktrees before creating Wave `4A` worktrees.
- [ ] Verify `.evidence/` directory exists for capturing check/test logs.
- [ ] Confirm `orchestrator_capabilities` once before spawning Wave `4A` worktree delegates.

### Ready-to-Use Coordinator Kickoff Prompt

```markdown
You are the coordinator executing **Track 4: `mechanical-base` & `cad/core` De-Bloat, Crate Boundary Cleanup & Kernel Deduplication** in `/home/chris/01_Projects/ts-boardstudio2` on branch `dev`.

### Plan & Guardrails
Read and execute `docs/plans/case-simplification/04-mechanical-base-and-cad-core-debloat.md` strictly wave-by-wave (`4A` → `4B` → `4C` → `4D`).
Follow all rules in `AGENTS.md`, `CODING_STANDARDS.md`, and `docs/agents/model-routing.md`:
1. Call `orchestrator_capabilities` once up front, then dispatch each wave's file-disjoint parallel lanes via `delegate_task` (`isolation: "worktree"`, `mode: "async"`) across providers per `docs/agents/model-routing.md`.
2. Perform each wave's tiny **Coordinator Prep** commit on `dev` BEFORE fanning out parallel lanes so every lane builds on the exact shared contract.
3. Include in every delegate brief:
   - Allowed search root: ONLY `/home/chris/01_Projects/ts-boardstudio2` (never `/` or parent dirs; use `rg`/`fd`, never `grep`/`find`).
   - Strict owned file list (do not touch files outside owned paths).
   - Crate-scoped checks only (`cargo test -p ...` / `cargo check -p ...`) under `exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9 && export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"`.
   - Surgical `rustfmt <files>` on any modified `cad/` files (never `cd cad && cargo fmt --all`).
   - `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` green everywhere.
4. After merging each wave's lanes, immediately `git worktree remove` all merged delegate worktrees, run the wave's verification matrix + `docs/plans/clean-slate-reduction/check_reduction.py` (logging verbose outputs to `.evidence/track4-wave-<id>.log`), and dispatch a read-only architectural review on Codex Sol (`gpt-6.2-sol`, `reasoningEffort: "high"`, `isolation: "shared"`) before advancing to the next wave.
5. On Wave `4A` and Wave `4D`, explicitly run `python3 scripts/build-web.py --providers-only`, `python3 cad/scripts/test-cad-browser.py`, and `cargo check -p boardstudio-web-worker-host --target wasm32-unknown-unknown --features cad --locked`.
6. Stop and report concisely if any cross-track seam (Track 1 legacy `CaseFeature` in `cad/core/src/layered/build.rs`, Track 2 `EnclosureArchitecture` dispatch, or Track 3 `live_interference` imports) diverges materially from the plan.
```
