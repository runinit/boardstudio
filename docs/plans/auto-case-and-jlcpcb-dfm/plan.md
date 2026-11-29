# Plan: Incomplete-Board Auto Case, Intelligent Placement & JLCPCB DFM

Architectural plan and implementation constraints for three connected capabilities across BoardStudio:
1. **Automatic buildable case generation on incomplete boards** with sane defaults so users get an immediately working 3D case (even from a bare key matrix with layout edits or a minimal MCU + switches layout).
2. **Intelligent, interference-free placement** of auto port openings, wireless batteries, perimeter closure bosses, tray/rigid standoffs, and gasket tabs around switches, hotswap sockets, stabilizers, MCUs, diodes, and module volumes.
3. **JLCPCB-baseline Design for Manufacturing (JLC3DP & JLCCNC)** rules, analytical CNC corner fillets, process-aware DFM validation across all bodies, and verified binary STL / AP214 STEP export.

---

## Non-Negotiable Constraints & Guardrails

1. **Preserve Existing Architecture Decisions & Wire Contracts:**
   - **ADR-0001 / ADR-0002:** Never mutate `document.outline` during case synthesis; fallback case outlines live strictly in read-time/resolved Case contours.
   - **ADR-0005 / ADR-0014:** Auto-synthesis is **pure at read time** inside `boardstudio-core-mechanical` (`effective_inputs` / `effective_document`). Never trigger automatic commits on read or Case-tab open; materialize synthesized configuration into `ProjectDoc` only on an explicit user `EditOperation`.
   - **ADR-0015 / ADR-0016:** Keep `CadOperation::Exact` verification in `Runtime::generate_current` and keep exports independent of whether the Case 3D viewport was previously opened.
   - **Format v8 Backward Compatibility:** All new struct fields in `core/crates/model` and `contracts/rust` MUST be additive with `#[serde(default, skip_serializing_if = ...)]`. Existing fixtures and `"2026-09-24"` constraints must continue deserializing cleanly. Keep `CaseBody::pcb_source` wire name `"pcb_source"`.
   - **Empty Board Admission Invariant:** An empty board (0 parts AND 0 valid outline contours) must continue returning `false` from `case_preparation_ready` (`an_unconfigured_or_unprepared_board_is_never_admitted` stays intact).
   - **Next Unused ADR Number:** Record this architecture decision as **ADR-0041** (`docs/adr/0041-auto-buildable-case-and-process-dfm.md`) and register it in [docs/adr/README.md](../../adr/README.md) so `scripts/check-adr-index.py` stays green.
2. **Safety, Workspace & UI Invariants:**
   - Preserve `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` in `core/crates/*`, `web/crates/runtime`, `cad/core/src/lib.rs`, and `cad/wasm/src/lib.rs`.
   - Keep `core/` and `cad/` workspaces decoupled (communicating via `boardstudio-contracts` / JSON fixtures).
   - Keep `ui_shared::DomEventListener` for UI DOM events (zero `Closure::wrap`/`.forget()` leaks), no raw `launch_virtual_dom` under `web/crates/*/src`, and follow [CODING_STANDARDS.md](../../../CODING_STANDARDS.md).
3. **Disjoint Lane Ownership & Build Lock:**
   - No file may be edited by two concurrent lanes in a wave.
   - All Rust/Python checks inside delegated worktrees run under blocking `flock 9` on `~/.cache/tmp/boardstudio-build.lock` with `BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"`. Format `cad/` files surgically with `rustfmt <files>`.

---

## Architecture & Domain Rules

### 1. Three-State Mechanical Lifecycle (`Auto`, `Authored`, `Disabled`)
- Add `#[serde(default, skip_serializing_if = "is_false")] pub mechanical_disabled: bool` alongside the existing `mechanical` field on both `ProjectDoc` and `PhysicalBoardInstance` (`core/crates/model/src/model/document.rs`).
- **Auto (`mechanical == None && !mechanical_disabled`):** Whenever `case_outline_available` is true (`current_outline_ready` OR board has `>= 1` non-utility part), `effective_inputs()` and `effective_document()` synthesize a valid default `MechanicalConfiguration` (for both `MechanicalTarget::Board` and `MechanicalTarget::Instance`).
- **Authored (`mechanical == Some(cfg)`):** Persisted configuration; any `MechanicalEdit` on an `Auto` target seeds from the synthesized config in that atomic Undo step.
- **Disabled (`mechanical == None && mechanical_disabled == true`):** Set by disabling/removing the mechanical stack so legacy manual `case_bodies` remain supported without re-synthesizing.
- Preserve existing unconfigured split-pair `MechanicalChange::Enable` / `Remove` behavior tested by `core/tests/mechanical_integration/mech_chunk0.rs` and `mech_chunk1.rs`.

### 2. Incomplete-Board Auto-Synthesis & Fallbacks
- **Fallback Case Contour:** If a board has `>= 1` non-utility part but no valid outline contours (missing outline, unclosed/self-intersecting outline, disconnected matrix islands, overhang, or narrow neck causing PCB-only outline error), derive a temporary Case-only contour via `kernel::outline::envelope` (`margin = 4.0 mm`, `bridge_width = 6.0 mm`, `Fillet(2.0 mm)`) and emit a `Scope::Case` `Warning`.
- **Decoupled Readiness:** Decouple `BoardReadiness.case_ready` (`dispatch.rs`) and `case_preparation_ready` (`case_readiness.rs`) from `BoardReadiness.pcb` so missing routing, missing nets, or missing MCU never block Case generation.
- **Default Configuration (`default_configuration`):** `method = Printed`, profile `Jlc3dpFdm`, `mount = Tray`, `wall_thickness = 2.0`, `bottom_thickness = 3.0`, `clearance = 0.4`, `plate_foam_thickness = 0.0`, `bottom_foam_thickness = 0.0` (with 2.5 mm under-PCB clearance).
- **Switch & Stabilizer Resilience:**
  - `ceoloide/switch_choc_v1_v2` with both `choc_v1_support` and `choc_v2_support` true defaults to `ChocV1` (`1.3 mm` plate, `3.5 mm` datum, `Info` diagnostic).
  - Add `MechanicalSwitchFamily::GateronLowProfile` (`ceoloide/switch_gateron_ks27_ks33`: `14.0×14.0 mm`, `1.2 mm` plate, `4.0 mm` datum).
  - Unknown/custom switches synthesize a provisional `14.0×14.0 mm` MX cutout with `Warning` (non-blocking).
  - Wide keys without supported stabilizer profiles (`3u`, `6u`, `7u` where not explicitly mapped) emit `Warning` and fall back safely instead of hard-blocking.
- **Synchronous Closure Resolution:** When `closure_mounts.is_none()`, `mechanical::resolve()` computes collision-free mounts synchronously so Case preview and export work without waiting for the async `InitializeClosures` UI flow.
- **Keep Blocked (Hard Errors):** Completely empty boards (0 parts and 0 contours), invalid/non-finite/zero user dimensions, self-intersecting user polygons, mixed switch datums on one plate, impossible vertical stacks (`plate_foam > plate_to_pcb`, `gasket_travel >= plate_to_pcb`, `integrated_plate_frame` with `Gasket`/`PcbFr4`, `boss_diameter <= hole_diameter`), failed CAD B-reps, or explicit user-placed mounts/openings colliding with hard obstacles or falling outside contours.

### 3. Unified 2.5D Keepout Map & 5-Stage Interference-Free Placement
Compute a deterministic world-space `KeepoutMap` (`Plate`, `PcbTop`, `PcbBottom`, `FullStack`) covering:
- `SwitchCutout`, `SwitchHousing` (full housing body, not just hole), `HotswapSocket` (from `hotswap: true` on `B.Cu`), `KeycapEnvelope`, `Stabilizer`, `ComponentBody` (MCU, diode, LED, encoder, display + `clearance_volumes`), `ModuleVolume`, `BatteryAndCable`, `PortAccessCorridor`, and `ExistingHardware`.

Place features sequentially so fixed interfaces win first and mounts/gaskets flow cleanly around them:
1. **Auto Port & Side-Access Openings:** Bundled generator specs for `mcu_nice_nano`, `mcu_promicro`, `mcu_supermini_nrf52840`, `trrs_pj320a`, `power_switch_smd_side`, and `reset_switch_smd_side`; bounded raycast (`<= 18.0 mm`) to case wall; floor clamping (`>= bottom_z + min_floor`); skip if overlapped by user opening or listed in `disabled_auto_ports`.
2. **Wireless Battery Auto-Placement:** Search `eroded(pcb_contours, edge_margin) \ (PcbBottom ∪ PortAccessCorridor)` at `0°`/`90°` (`30×20×6` → `25×15×5`); if none fits without collision on compact boards, omit auto-battery with `Warning` instead of blocking.
3. **Perimeter Closure Bosses:** Sector-balanced angular sampling around centroid (`target = clamp(round_even(perimeter / 110.0), 4, 12)`, down to `2–3` on tiny pads), perimeter rim preferred (`pcb_outer + clearance` to `case_outer - min_wall`), interior voids fallback for tray/rigid shells, deterministic `(x, y)` tie-break, cascade hardware-tier step-down and count reduction on tight boards.
4. **Tray / Rigid Standoffs:** Search cleared interior voids avoiding all PCB/switch/hotswap/stabilizer/battery keepouts; auto-populate `boss_diameter` from active process hardware rules.
5. **Gasket Supports & Tabs:** Feed complete `KeepoutMap` into `OuterGasket` (graceful `6 → 4 → 2` count and `[20, 14, 10, 8] mm` tab fallback) and `InternalGasket` (reconcile `HeatSet ↔ Tapped` on process switch, extend auto-length down to `5 mm`).

### 4. JLCPCB Baseline Process Profiles, DFM Rules & Verified Export
Add `ManufacturingProcessProfile` (`Jlc3dpFdm`, `Jlc3dpSla`, `Jlc3dpMjfSls`, `JlcCncMetal`, `JlcCncPlastic`, `JlcPcbFr4`) on `MechanicalPartProcess` (`constraints_version` `"2026-11-jlc-v1"`, backward-compatible with `"2026-09-24"`):

| Profile | Min Wall (Err / Warn) | Min Floor / Pocket Floor (Err / Warn) | Min Web (Err / Warn) | Min Hole Ø (Err / Warn) | Boss Radial Wall (Clr / Insert or Tap) | CNC Pocket R & Depth:R | Key Rules |
|---|---|---|---|---|---|---|---|
| `Jlc3dpFdm` | 0.8 / 1.2 mm | 0.8 / 1.2 mm | 0.8 / 1.2 mm | 1.0 / 1.5 mm | 1.2 / 1.6 mm | N/A | Warn unsupported bridges > 10 mm |
| `Jlc3dpSla` | 0.8 / 1.0 mm | 0.8 / 1.0 mm | 0.6 / 0.8 mm | 0.8 / 1.0 mm | 1.0 / 1.2 mm | N/A | **Error** on `HeatSet` inserts |
| `Jlc3dpMjfSls` | 0.8 / 1.0 mm | 0.8 / 1.0 mm | 0.6 / 0.8 mm | 1.0 / 1.5 mm | 1.0 / 1.4 mm | N/A | Warn deep narrow powder cavities < 2 mm |
| `JlcCncMetal` | 0.8 / 1.0 mm | 0.8 / 1.0 mm | 0.8 / 1.0 mm | 1.0 / 1.5 mm | 1.0 / 1.0 mm | R ≥ 1.0 (rec 1.5), ≤ 6:1 | **Error** sharp cavity (`R=0`), `HeatSet`, captive hex nut; Warn closed-top side ports |
| `JlcCncPlastic` | 1.2 / 1.5 mm | 1.2 / 1.5 mm | 1.2 / 1.5 mm | 1.2 / 1.5 mm | 1.5 / 1.5 mm | R ≥ 1.5, ≤ 4:1 | Warn direct tapping in Acrylic |
| `JlcPcbFr4` | N/A | 1.6 mm | 1.0 / 1.2 mm | 0.5 mm / 1.0 mm slot | N/A | R ≥ 0.5 (rec 0.8) | Existing JLCPCB FR-4 plate rules |

- **Analytical CNC Cavity Fillets:** `CaseBody.cavity_corner_radius: Option<f64>` rounds internal tray/gasket pockets with exact `cavalier_contours` circular arcs so AP214 STEP emits `CYLINDRICAL_SURFACE` fillets and STLs tessellate cleanly. CNC `OuterGasket` substitutes tapped blind holes instead of captive hex-nut pockets.
- **Verified STL Export (`cad/core/src/export/stl.rs`):** Keep `0.1 mm / 0.5 rad` for WebGL preview; add `ExportMeshOptions` (`0.01 mm` deflection / `0.087 rad` ~5° default for `JLC3DP`) with `cad/core` binary STL export verifying `f32`-quantized 2-manifold watertightness (`closed_oriented_edges_iter`), strictly positive signed volume, recomputed `f32` outward normals, mm header, and `StlVerificationReport` + `dfm-report.json`.

---

## Execution Waves

- **Wave 1 — Foundation (`contracts/rust`, `core/crates/model`, `docs/adr`):** Sequential lane adding `ADR-0041`, additive schema types/enums, and `case_outline_available` / decoupled `case_preparation_ready`.
- **Wave 2 — Incomplete-Board Synthesis & Defaults (2 parallel lanes):**
  - Lane 2A (`core/crates/kernel`, `core/crates/engine`): fallback case envelope synthesis, `BoardReadiness.case_ready` decoupling, analytical `cavity_corner_radius` corner filleting.
  - Lane 2B (`core/crates/mechanical`): 3-state `effective_inputs` / `effective_document`, buildable `default_configuration`, resilient switch/stabilizer fallbacks, synchronous mount resolution.
- **Wave 3 — Unified Keepouts, Placement & Auto Ports (`core/crates/mechanical`):** Single-crate coordinated pass implementing `keepouts.rs` (`KeepoutMap`), `ports.rs` (generator auto-port specs & raycast openings), `placement.rs` (5-stage interference-free mount/closure/battery placement), and wiring `KeepoutMap` + compact fallback/reconciliation into `gasket.rs`, `gasket/internal.rs`, `construction.rs`, and `mechanical.rs`.
- **Wave 4 — JLCPCB DFM & Verified STL/STEP Export (2 parallel lanes):**
  - Lane 4A (`core/crates/mechanical`): `dfm.rs` multi-body checker, CNC tapped-hole `OuterGasket` substitution, `mechanical_checks.rs` + process presets.
  - Lane 4B (`cad/core`, `cad/wasm`): export-grade tessellation (`mesh_profile_for_export`), `cad/core/src/export/stl.rs` watertight binary STL verifier/writer, `export_stl_body` WASM binding.
- **Wave 5 — Runtime, Case & Export Workspaces (Sequential `5A -> 5B`):**
  - Lane 5A (`web/crates/worker-host`, `web/crates/host`, `web/crates/runtime`): verified `export_stl_body` transport in `cad_worker`, auto-case consumption in `captured_case.rs`, verified CAD STL routing in `mechanical_export.rs` / `mechanical_package.rs`, `dfm-report.json`, process-grouped ZIP + standalone JLC3DP/JLCCNC export methods independent of prior Case preview.
  - Lane 5B (`web/crates/case`, `web/crates/ui-model`, `web/crates/workspaces`): immediate auto-case landing UX, JLCPCB Manufacturing Preset selector, grouped DFM diagnostics with 1-click fixes, per-port auto-opening toggles, and direct JLC3DP/JLCCNC quick exports in `ExportWorkspace`.

## Progress Tracker
- [x] Wave 1 — Foundation (`contracts/rust`, `core/crates/model`, `docs/adr`) (`319d7f4b0`)
- [x] Wave 2 — Incomplete-Board Synthesis & Defaults (`bd4ee8f14` + `204012722` + Pass XD `e60f4514`)
- [x] Wave 3 — Unified Keepouts, Placement & Auto Ports (`1ac9f50d3`)
- [x] Wave 4 — JLCPCB DFM Engine (`e8e0d0e60`) & Verified STL/STEP Export (`d4d311330`)
- [x] Wave 5 — Runtime, Case & Export Workspaces (`f88c03523` + `0c3eb4df2`) + Final Gate
